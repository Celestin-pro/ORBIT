<#
.SYNOPSIS
    Configuration Windows de l'agent ORBIT sur le PC fixe, appelée par ORBIT-Hote-Setup.exe.

.DESCRIPTION
    Même travail que host/host_setup.ps1 (installation à la main), mais sans question :
    l'installeur l'exécute en administrateur, fenêtre cachée.

      -Action installer    pare-feu + tâche planifiée « CloudGamingAgent » + démarrage de l'agent
      -Action arreter      arrête l'agent et orbit-sender (avant une mise à jour)
      -Action desinstaller arrête tout, supprime la tâche et les règles du pare-feu

    Les données de l'agent (%APPDATA%\CloudGamingAgent : appairages, certificat, réglages)
    ne sont jamais supprimées : une réinstallation garde les portables déjà appairés.
    Journal : %ProgramData%\ORBIT\hote-config.log
#>
param(
    [Parameter(Mandatory)] [ValidateSet('installer', 'arreter', 'desinstaller')] [string] $Action,
    [string] $Dossier = $PSScriptRoot,
    [switch] $ReseauPrive
)

$ErrorActionPreference = 'Stop'
$Tache = 'CloudGamingAgent'

$journalDir = Join-Path $env:ProgramData 'ORBIT'
New-Item -ItemType Directory -Force -Path $journalDir | Out-Null
Start-Transcript -Path (Join-Path $journalDir 'hote-config.log') -Append | Out-Null

function Stop-Agent {
    Stop-ScheduledTask -TaskName $Tache -ErrorAction SilentlyContinue
    # orbit-sender (vidéo + entrées) et le Python embarqué de CETTE installation
    Get-Process orbit-sender -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Get-Process python, pythonw -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($Dossier, 'OrdinalIgnoreCase') } |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
}

function Remove-Regles {
    # « CloudGaming* » : règles créées par l'ancien host_setup.ps1
    Get-NetFirewallRule -DisplayName 'CloudGaming*' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
    Get-NetFirewallRule -DisplayName 'ORBIT hote*' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
}

# Utilisateur de la session ouverte (celui qui joue), et non le compte administrateur qui a
# pu valider l'élévation : l'agent doit tourner dans SA session pour capturer son écran.
function Get-UtilisateurSession {
    $u = (Get-CimInstance Win32_ComputerSystem).UserName
    if (-not $u) { $u = "$env:USERDOMAIN\$env:USERNAME" }
    return $u
}

try {
    switch ($Action) {
        'arreter' {
            Stop-Agent
        }

        'desinstaller' {
            Stop-Agent
            Unregister-ScheduledTask -TaskName $Tache -Confirm:$false -ErrorAction SilentlyContinue
            Remove-Regles
            Write-Host 'Agent désinstallé (données conservées dans %APPDATA%\CloudGamingAgent).'
        }

        'installer' {
            $pyw = Join-Path $Dossier 'python\pythonw.exe'
            $agent = Join-Path $Dossier 'agent.py'
            if (-not (Test-Path $pyw)) { throw "Python embarqué introuvable : $pyw" }
            if (-not (Test-Path $agent)) { throw "agent.py introuvable : $agent" }

            Write-Host '[1/3] Pare-feu'
            Remove-Regles
            # Une ancienne règle « bloquer Python » (alerte du pare-feu refusée) passerait avant les nôtres
            Get-NetFirewallRule -Action Block -ErrorAction SilentlyContinue |
                Where-Object DisplayName -match 'python' | Remove-NetFirewallRule
            $profils = 'Private', 'Domain'
            New-NetFirewallRule -DisplayName 'ORBIT hote - agent (TCP 47800)' -Direction Inbound -Protocol TCP -LocalPort 47800 -Action Allow -Profile $profils | Out-Null
            New-NetFirewallRule -DisplayName 'ORBIT hote - entrees (UDP 5001)' -Direction Inbound -Protocol UDP -LocalPort 5001 -Action Allow -Profile $profils | Out-Null
            New-NetFirewallRule -DisplayName 'ORBIT hote - retour video (UDP 5003)' -Direction Inbound -Protocol UDP -LocalPort 5003 -Action Allow -Profile $profils | Out-Null
            New-NetFirewallRule -DisplayName 'ORBIT hote - mDNS (UDP 5353)' -Direction Inbound -Protocol UDP -LocalPort 5353 -Action Allow -Profile $profils | Out-Null

            if ($ReseauPrive) {
                Get-NetConnectionProfile | Where-Object NetworkCategory -eq 'Public' |
                    Set-NetConnectionProfile -NetworkCategory Private
                Write-Host '  réseau actuel passé en profil Privé'
            }

            Write-Host '[2/3] Tâche planifiée'
            $user = Get-UtilisateurSession
            Write-Host "  utilisateur : $user"
            Stop-Agent
            $tacheAction = New-ScheduledTaskAction -Execute $pyw -Argument "`"$agent`"" -WorkingDirectory $Dossier
            $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
            # Session interactive (obligatoire pour capturer l'écran) + droits élevés (jeux lancés en admin)
            $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
            $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
                -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
            Register-ScheduledTask -TaskName $Tache -Action $tacheAction -Trigger $trigger -Principal $principal `
                -Settings $settings -Description 'Agent ORBIT (cloud gaming maison)' -Force | Out-Null

            Write-Host '[3/3] Démarrage'
            Start-ScheduledTask -TaskName $Tache
            $ok = $false
            for ($i = 0; $i -lt 15 -and -not $ok; $i++) {
                Start-Sleep -Seconds 1
                $ok = [bool](Get-NetTCPConnection -LocalPort 47800 -State Listen -ErrorAction SilentlyContinue)
            }
            if ($ok) { Write-Host '  agent en ligne sur le port 47800' }
            else { Write-Warning "l'agent ne répond pas encore : voir %APPDATA%\CloudGamingAgent\logs\agent.log" }
        }
    }
    exit 0
}
catch {
    Write-Error $_
    exit 1
}
finally {
    Stop-Transcript | Out-Null
}
