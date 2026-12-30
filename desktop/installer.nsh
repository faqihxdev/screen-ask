; Tauri's default folder also holds the T3 connection, so install where install.ps1 does.
!macro UseProgramsFolder
  ${If} $INSTDIR == "$LOCALAPPDATA\ScreenAsk"
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\ScreenAsk"
  ${EndIf}
!macroend

!define MUI_CUSTOMFUNCTION_GUIINIT ShowProgramsFolder
Function ShowProgramsFolder
  !insertmacro UseProgramsFolder
FunctionEnd

; A silent install has no window, so the function above never runs.
!macro NSIS_HOOK_PREINSTALL
  !insertmacro UseProgramsFolder
  SetOutPath $INSTDIR
!macroend

!macro NSIS_HOOK_PREFINISHPAGE
  !define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    Delete "$SMSTARTUP\ScreenAsk.lnk"
    ${If} $DeleteAppDataCheckboxState = 1
      ; The scratch folder stays, because it can hold files that agents made.
      Delete "$LOCALAPPDATA\ScreenAsk\session.bin"
      RMDir "$LOCALAPPDATA\ScreenAsk"
      Delete "$APPDATA\ScreenAsk\settings.json"
      RMDir "$APPDATA\ScreenAsk"
    ${EndIf}
  ${EndIf}
!macroend
