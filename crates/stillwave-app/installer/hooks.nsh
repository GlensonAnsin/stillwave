!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Setting up the virtual microphone (VB-Cable)..."
  nsExec::ExecToLog 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\install-vbcable.ps1"'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONINFORMATION "Stillwave could not set up the virtual microphone automatically (no internet?). Connect to the internet and run the installer again. Details: %TEMP%\stillwave-vbcable.log"
  ${EndIf}
!macroend
