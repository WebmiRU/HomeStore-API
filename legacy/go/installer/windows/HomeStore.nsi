Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"

!ifndef PAYLOAD_EXE
  !error "PAYLOAD_EXE must point to the compiled executable"
!endif
!ifndef PAYLOAD_FRONTEND
  !error "PAYLOAD_FRONTEND must point to the generated frontend file mask"
!endif
!ifndef PAYLOAD_FONTS
  !error "PAYLOAD_FONTS must point to the packaged font file mask"
!endif
!ifndef OUTPUT
  !error "OUTPUT must be the installer executable"
!endif
!ifndef APPICON
  !error "APPICON must point to HomeStore.ico"
!endif

; Keep the product name short: MUI uses it in fixed-height welcome
; and finish headings. A long development version would clip those headings.
Name "HomeStore"
!ifdef APPVERSION
  Caption "$(VersionedSetupCaption)"
  BrandingText "HomeStore v${APPVERSION}"
!else
  BrandingText "HomeStore"
!endif
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\HomeStore"
InstallDirRegKey HKCU "Software\HomeStore" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUninstDetails show

!define MUI_ICON "${APPICON}"
!define MUI_UNICON "${APPICON}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\HomeStore.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Запустить HomeStore"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

!ifdef APPVERSION
  LangString VersionedSetupCaption ${LANG_RUSSIAN} "Установка HomeStore v${APPVERSION}"
  LangString VersionedSetupCaption ${LANG_ENGLISH} "HomeStore v${APPVERSION} Setup"
  !ifndef APPVERSION_NUMERIC
    !error "APPVERSION_NUMERIC must contain the four-part Windows file version"
  !endif
  VIProductVersion "${APPVERSION_NUMERIC}"
  VIFileVersion "${APPVERSION_NUMERIC}"
  VIAddVersionKey /LANG=${LANG_RUSSIAN} "ProductName" "HomeStore"
  VIAddVersionKey /LANG=${LANG_RUSSIAN} "FileDescription" "Установщик HomeStore"
  VIAddVersionKey /LANG=${LANG_RUSSIAN} "FileVersion" "${APPVERSION}"
  VIAddVersionKey /LANG=${LANG_RUSSIAN} "ProductVersion" "${APPVERSION}"
  VIAddVersionKey /LANG=${LANG_RUSSIAN} "LegalCopyright" "HomeStore"
  VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductName" "HomeStore"
  VIAddVersionKey /LANG=${LANG_ENGLISH} "FileDescription" "HomeStore Setup"
  VIAddVersionKey /LANG=${LANG_ENGLISH} "FileVersion" "${APPVERSION}"
  VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductVersion" "${APPVERSION}"
  VIAddVersionKey /LANG=${LANG_ENGLISH} "LegalCopyright" "HomeStore"
!endif

LangString Core ${LANG_RUSSIAN} "HomeStore (обязательно)"
LangString Core ${LANG_ENGLISH} "HomeStore (required)"
LangString Desktop ${LANG_RUSSIAN} "Создать ярлык на рабочем столе"
LangString Desktop ${LANG_ENGLISH} "Create desktop shortcut"
LangString Startup ${LANG_RUSSIAN} "Автозапуск программы"
LangString Startup ${LANG_ENGLISH} "Start HomeStore with Windows"
LangString StopError ${LANG_RUSSIAN} "Не удалось остановить HomeStore. Завершите программу через трей и повторите установку."
LangString StopError ${LANG_ENGLISH} "Could not stop HomeStore. Exit from the tray and retry."
LangString DataKept ${LANG_RUSSIAN} "Настройки, базы данных, изображения и резервные копии сохранены."
LangString DataKept ${LANG_ENGLISH} "Configuration, databases, images and backups have been kept."

Function .onInit
  SetShellVarContext current
FunctionEnd

Function un.onInit
  SetShellVarContext current
FunctionEnd

Section "$(Core)" SEC_CORE
  SectionIn RO
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  ; Stop only the app in this installation, not all processes named HomeStore.
  IfFileExists "$INSTDIR\HomeStore.exe" 0 install_files
  ClearErrors
  ExecWait '"$INSTDIR\HomeStore.exe" -quit' $0
  IfErrors stop_failed
  StrCmp $0 0 0 stop_failed
  Sleep 750
  Goto install_files
  stop_failed:
    MessageBox MB_ICONSTOP "$(StopError)" /SD IDOK
    SetErrorLevel 1
    Abort
  install_files:
  ; Only generated program files; never recursively delete data/.
  SetOverwrite on
  File /oname=HomeStore.exe "${PAYLOAD_EXE}"
  RMDir /r "$INSTDIR\data\frontend"
  SetOutPath "$INSTDIR\data\frontend"
  File /r "${PAYLOAD_FRONTEND}"
  RMDir /r "$INSTDIR\data\fonts"
  SetOutPath "$INSTDIR\data\fonts"
  File /r "${PAYLOAD_FONTS}"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\HomeStore" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore" "DisplayName" "HomeStore"
  !ifdef APPVERSION
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore" "DisplayVersion" "${APPVERSION}"
  !endif
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore" "DisplayIcon" "$INSTDIR\HomeStore.exe,0"
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore" "NoRepair" 1
  ; Clear the old desktop shortcut so unchecking it on an upgrade takes effect.
  Delete "$DESKTOP\HomeStore.lnk"
  CreateShortCut "$SMPROGRAMS\HomeStore.lnk" "$INSTDIR\HomeStore.exe" "" "$INSTDIR\HomeStore.exe" 0
SectionEnd

; Sections are selected by default unless marked /o.
Section "$(Desktop)" SEC_DESKTOP
  SetOutPath "$INSTDIR"
  CreateShortCut "$DESKTOP\HomeStore.lnk" "$INSTDIR\HomeStore.exe" "" "$INSTDIR\HomeStore.exe" 0
SectionEnd

; Autostart is selected by default and applies only to the installing Windows user.
Section "$(Startup)" SEC_STARTUP
  ClearErrors
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HomeStore" '"$INSTDIR\HomeStore.exe" -background'
  ${If} ${Errors}
    MessageBox MB_ICONEXCLAMATION "Could not enable HomeStore autostart." /SD IDOK
  ${EndIf}
SectionEnd

; Honor the user's selection on upgrades, and remove the old startup shortcut.
Section "-ReconcileStartup"
  SectionGetFlags ${SEC_STARTUP} $0
  IntOp $0 $0 & ${SF_SELECTED}
  ${If} $0 == 0
    ClearErrors
    ReadRegStr $1 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HomeStore"
    ${IfNot} ${Errors}
      DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HomeStore"
    ${EndIf}
  ${EndIf}
  IfFileExists "$SMSTARTUP\HomeStore.lnk" 0 startup_done
  Delete "$SMSTARTUP\HomeStore.lnk"
  startup_done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  IfFileExists "$INSTDIR\HomeStore.exe" 0 remove_files
  ClearErrors
  ExecWait '"$INSTDIR\HomeStore.exe" -quit' $0
  IfErrors un_stop_failed
  StrCmp $0 0 0 un_stop_failed
  Sleep 750
  Goto remove_files
  un_stop_failed:
    MessageBox MB_ICONSTOP "$(StopError)" /SD IDOK
    SetErrorLevel 1
    Abort
  remove_files:
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HomeStore"
  Delete "$DESKTOP\HomeStore.lnk"
  Delete "$SMSTARTUP\HomeStore.lnk"
  Delete "$SMPROGRAMS\HomeStore.lnk"
  Delete "$INSTDIR\HomeStore.exe"
  RMDir /r "$INSTDIR\data\frontend"
  RMDir /r "$INSTDIR\data\fonts"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR\data"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore"
  DeleteRegKey HKCU "Software\HomeStore"
  DetailPrint "$(DataKept)"
SectionEnd
