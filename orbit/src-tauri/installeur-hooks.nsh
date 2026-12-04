; Crochets de l'installeur NSIS d'ORBIT (portable), utilisés par `tauri build` avec
; tauri.installeur.conf.json. Ils ouvrent le pare-feu Windows pour ce qui REÇOIT du réseau :
;   - orbit-player.exe : vidéo (UDP 5000) ;
;   - le Python embarqué : son (audio_receiver.py, UDP 5002) et détection du PC fixe (mDNS).
; Sans ces règles, Windows bloquerait la première session (ou afficherait une alerte qui
; demande un mot de passe administrateur). Profils Privé et Domaine seulement, comme sur le fixe.

!macro ORBIT_SUPPRIMER_REGLES
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="ORBIT - lecteur video"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="ORBIT - son et detection"'
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Une session restée ouverte verrouillerait les fichiers du lecteur
  nsExec::ExecToLog 'taskkill /F /IM orbit-player.exe'
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro ORBIT_SUPPRIMER_REGLES
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="ORBIT - lecteur video" dir=in action=allow program="$INSTDIR\bridge\player\orbit-player.exe" enable=yes profile=private,domain'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="ORBIT - son et detection" dir=in action=allow program="$INSTDIR\python\python.exe" enable=yes profile=private,domain'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM orbit-player.exe'
  !insertmacro ORBIT_SUPPRIMER_REGLES
!macroend
