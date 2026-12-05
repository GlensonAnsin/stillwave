!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Setting up the virtual microphone (VB-Cable)..."
  nsExec::ExecToLog 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\install-vbcable.ps1"'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONINFORMATION "Stillwave could not set up the virtual microphone automatically (no internet?). Connect to the internet and run the installer again. Details: %TEMP%\stillwave-vbcable.log"
  ${EndIf}

  ; The phone-as-microphone feature listens on the local network; allow it through Windows Firewall on private networks only.
  nsExec::Exec 'netsh advfirewall firewall delete rule name="Stillwave phone microphone"'
  Pop $0
  nsExec::Exec 'netsh advfirewall firewall add rule name="Stillwave phone microphone" dir=in action=allow program="$INSTDIR\stillwave-app.exe" profile=private enable=yes'
  Pop $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec '"$INSTDIR\stillwave-app.exe" --restore-default-mic'
  Pop $0
  nsExec::Exec 'netsh advfirewall firewall delete rule name="Stillwave phone microphone"'
  Pop $0
!macroend
