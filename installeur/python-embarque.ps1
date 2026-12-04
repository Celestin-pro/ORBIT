<#
.SYNOPSIS
    Prépare un Python autonome (copie d'une installation CPython + bibliothèques) à embarquer
    dans un installeur ORBIT.

.DESCRIPTION
    L'agent du PC fixe et le pont du portable sont en Python : pour que l'utilisateur n'ait
    rien à installer, chaque installeur apporte son propre Python dans un sous-dossier
    `python\`.

    On copie l'installation CPython officielle qui exécute ce script (sur GitHub Actions :
    celle d'actions/setup-python), puis on y installe les bibliothèques demandées avec pip.
    Une installation CPython Windows est déplaçable : python.exe retrouve sa bibliothèque
    standard par rapport à son propre dossier, sans registre. On garde tkinter (fenêtre du
    code d'appairage sur le fixe) et pip, ce que la distribution « embeddable » n'a pas.

    Le script finit par un test : le Python copié doit importer chaque module listé dans
    -Verifier, sinon il échoue (la construction s'arrête au lieu de livrer un installeur cassé).

.PARAMETER Destination
    Dossier à créer (vidé s'il existe).

.PARAMETER Requirements
    Fichier requirements.txt des bibliothèques à installer.

.PARAMETER Verifier
    Modules à importer pour valider le résultat (ex. fastapi, tkinter).

.EXAMPLE
    powershell -File installeur\python-embarque.ps1 -Destination paquet\python `
        -Requirements orbit\bridge\requirements.txt -Verifier fastapi,uvicorn,sounddevice
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Destination,
    [Parameter(Mandatory)] [string] $Requirements,
    [string[]] $Verifier = @()
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$source = (& python -c "import sys; print(sys.base_prefix)").Trim()
$version = (& python -c "import sys; print('%d.%d.%d' % sys.version_info[:3])").Trim()
if (-not (Test-Path (Join-Path $source 'python.exe'))) {
    throw "Installation Python introuvable dans $source"
}
Write-Host "Python source : $source ($version)"

if (Test-Path $Destination) { Remove-Item -Recurse -Force $Destination }
New-Item -ItemType Directory -Force -Path $Destination | Out-Null
$Destination = (Resolve-Path $Destination).Path

# Copie de l'installation, sans ce qui ne sert pas à l'exécution :
# tests de la bibliothèque standard, en-têtes C, .lib, documentation, démos Tk, caches.
$exclusDossiers = @('__pycache__', 'test', 'tests', 'idle_test', 'include', 'libs', 'Doc',
                    'Tools', 'demos', 'Scripts')
robocopy $source $Destination /E /NFL /NDL /NJH /NJS /NP /XD @exclusDossiers /XF '*.pyc' | Out-Null
# robocopy : 0 à 7 = succès (8 et plus = erreur)
if ($LASTEXITCODE -ge 8) { throw "robocopy a échoué (code $LASTEXITCODE)" }
$global:LASTEXITCODE = 0

# Les paquets que setup-python a pu installer dans sa propre copie ne nous concernent pas :
# on repart d'un site-packages qui ne contient que pip.
$site = Join-Path $Destination 'Lib\site-packages'
Get-ChildItem $site | Where-Object { $_.Name -notmatch '^pip' } | Remove-Item -Recurse -Force

$py = Join-Path $Destination 'python.exe'
# -s : ignorer le site-packages de l'utilisateur de la machine de construction
& $py -s -m pip install --disable-pip-version-check --no-warn-script-location `
    --no-compile -r $Requirements
if ($LASTEXITCODE -ne 0) { throw "pip install a échoué" }

# Nettoyage après pip : caches et dossiers de tests des bibliothèques installées.
Get-ChildItem $Destination -Recurse -Directory -Force |
    Where-Object { $_.Name -in @('__pycache__', 'tests', 'test') -and $_.FullName -like "$site*" } |
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
$scripts = Join-Path $Destination 'Scripts'
if (Test-Path $scripts) { Remove-Item -Recurse -Force $scripts }

# Précompilation (.pyc) : une fois installé dans Program Files, Python ne peut plus écrire
# ses caches ; sans eux, chaque démarrage recompilerait FastAPI & co (1 à 2 s de plus).
& $py -s -m compileall -q -j 0 (Join-Path $Destination 'Lib') | Out-Null
if ($LASTEXITCODE -ne 0) { Write-Warning "compileall a signalé des fichiers non compilables (sans gravité)" }
$global:LASTEXITCODE = 0

# Vérification depuis le Python copié (et non celui de la machine de construction).
if ($Verifier.Count -gt 0) {
    $liste = ($Verifier | ForEach-Object { $_.Trim() }) -join ','
    & $py -s -c "import importlib, sys; [importlib.import_module(m) for m in '$liste'.split(',')]; print('modules OK :', '$liste', '- Python', sys.version.split()[0], sys.prefix)"
    if ($LASTEXITCODE -ne 0) { throw "le Python embarqué n'importe pas tous les modules ($liste)" }
}

$taille = (Get-ChildItem $Destination -Recurse -File | Measure-Object Length -Sum).Sum / 1MB
Write-Host ("Python embarqué prêt : {0} ({1:N0} Mo)" -f $Destination, $taille) -ForegroundColor Green
