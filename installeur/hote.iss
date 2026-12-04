; ORBIT-Hote-Setup.exe : installeur du PC FIXE (Inno Setup 6).
;
; Contenu (préparé par .github/workflows/installeurs.yml dans installeur\sortie\hote\) :
;   agent.py & co (dossier host\ du dépôt), python\ (Python embarqué + bibliothèques),
;   orbit-sender\ (exe + DLL FFmpeg LGPL), licences\, hote-config.ps1.
;
; Compilation à la main (Windows) : iscc /DVersion=0.4.0 installeur\hote.iss
; Le résultat va dans installeur\sortie\ORBIT-Hote-Setup.exe.

#ifndef Version
  #define Version "0.4.0"
#endif
#ifndef Paquet
  #define Paquet "sortie\hote"
#endif

[Setup]
; AppId : ne jamais le changer (Windows s'en sert pour reconnaître les mises à jour)
AppId={{6F1C2B7E-4D0A-4E2B-9C51-0B8E3A7D9F42}
AppName=ORBIT Hôte
AppVersion={#Version}
AppVerName=ORBIT Hôte {#Version}
AppPublisher=Célestin
AppPublisherURL=https://github.com/Celestin-pro/ORBIT
AppSupportURL=https://github.com/Celestin-pro/ORBIT/issues
DefaultDirName={autopf}\ORBIT Hote
DefaultGroupName=ORBIT Hôte
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=sortie
OutputBaseFilename=ORBIT-Hote-Setup
SetupIconFile=..\orbit\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\orbit.ico
UninstallDisplayName=ORBIT Hôte
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=no

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Messages]
fr.FinishedLabel=L'agent ORBIT tourne maintenant sur ce PC et démarrera à chaque ouverture de session.%n%nSur le PC portable, ouvre l'appli ORBIT : ce PC apparaît dans « Choisir un PC ». Choisis-le, puis entre le code qui s'affichera ici.

[Tasks]
Name: "vigem"; Description: "Installer le pilote de manette virtuelle ViGEmBus (nécessaire pour jouer à la manette ; téléchargé par winget)"
Name: "reseauprive"; Description: "Passer le réseau actuel en profil « Privé » (à cocher seulement si c'est ta box : en profil Public, le portable ne trouvera pas ce PC)"; Flags: unchecked

[Files]
Source: "{#Paquet}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\orbit\src-tauri\icons\icon.ico"; DestDir: "{app}"; DestName: "orbit.ico"; Flags: ignoreversion

[Icons]
Name: "{group}\Journal de l'agent ORBIT"; Filename: "{userappdata}\CloudGamingAgent\logs"
Name: "{group}\Désinstaller ORBIT Hôte"; Filename: "{uninstallexe}"

[Run]
Filename: "{cmd}"; Parameters: "/c winget install -e --id ViGEm.ViGEmBus --silent --accept-package-agreements --accept-source-agreements"; \
  StatusMsg: "Installation du pilote de manette (ViGEmBus)..."; Flags: runhidden waituntilterminated; Tasks: vigem
Filename: "powershell.exe"; \
  Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\hote-config.ps1"" -Action installer -Dossier ""{app}"""; \
  StatusMsg: "Pare-feu, démarrage automatique et lancement de l'agent..."; Flags: runhidden waituntilterminated; Tasks: not reseauprive
Filename: "powershell.exe"; \
  Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\hote-config.ps1"" -Action installer -Dossier ""{app}"" -ReseauPrive"; \
  StatusMsg: "Pare-feu, démarrage automatique et lancement de l'agent..."; Flags: runhidden waituntilterminated; Tasks: reseauprive

[UninstallRun]
Filename: "powershell.exe"; \
  Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\hote-config.ps1"" -Action desinstaller -Dossier ""{app}"""; \
  Flags: runhidden waituntilterminated; RunOnceId: "ORBITHoteDesinstaller"

[UninstallDelete]
; caches Python créés après l'installation (les données de l'agent, dans %APPDATA%, restent)
Type: filesandordirs; Name: "{app}\python"
Type: filesandordirs; Name: "{app}\__pycache__"
Type: filesandordirs; Name: "{app}\orbit-sender"

[Code]
// Avant de copier les fichiers : arrêter l'agent (ancienne installation à la main comprise)
// et orbit-sender, sinon leurs fichiers seraient verrouillés pendant une mise à jour.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/End /TN CloudGamingAgent', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM orbit-sender.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  if FileExists(ExpandConstant('{app}\hote-config.ps1')) then
    Exec('powershell.exe', '-NoProfile -ExecutionPolicy Bypass -File "' + ExpandConstant('{app}\hote-config.ps1') +
         '" -Action arreter -Dossier "' + ExpandConstant('{app}') + '"', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
