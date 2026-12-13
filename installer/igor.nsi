Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
Name "Igor Browser"
OutFile "..\dist\IgorBrowser-Setup.exe"
; instalacja tylko dla użytkownika = bez admina i aktualizacje po cichu
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\IgorBrowser"
SetCompressor /SOLID lzma
!define MUI_ICON "..\assets\igor.ico"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\IgorBrowser"
!define MUI_FINISHPAGE_RUN "$INSTDIR\IgorBrowser.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Polish"

Var Update
Var Relaunch

Function .onInit
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Update 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/RUN" $1
  ${IfNot} ${Errors}
    StrCpy $Relaunch 1
  ${EndIf}
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  ; czekamy, aż przeglądarka zwolni swój plik
  StrCpy $2 0
  wait:
  ClearErrors
  Delete "$INSTDIR\IgorBrowser.exe"
  ${If} ${FileExists} "$INSTDIR\IgorBrowser.exe"
    IntOp $2 $2 + 1
    ${If} $2 > 60
      MessageBox MB_RETRYCANCEL "Zamknij Igor Browser, żeby dokończyć instalację." /SD IDCANCEL IDRETRY retry
      Abort
      retry:
      StrCpy $2 0
    ${EndIf}
    Sleep 500
    Goto wait
  ${EndIf}
  File /oname=IgorBrowser.exe "..\dist\IgorBrowser.exe"
  File "..\dist\WebView2Loader.dll"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Igor Browser.lnk" "$INSTDIR\IgorBrowser.exe"
  ${IfNot} $Update == 1
    CreateShortcut "$DESKTOP\Igor Browser.lnk" "$INSTDIR\IgorBrowser.exe"
  ${EndIf}
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "Igor Browser"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "0.1 DEV BUILD"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\IgorBrowser.exe"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  ${If} $Relaunch == 1
    Exec '"$INSTDIR\IgorBrowser.exe"'
  ${EndIf}
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\IgorBrowser.exe"
  ${If} ${FileExists} "$INSTDIR\IgorBrowser.exe"
    MessageBox MB_OK "Najpierw zamknij Igor Browser." /SD IDOK
    Abort
  ${EndIf}
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Igor Browser.lnk"
  Delete "$DESKTOP\Igor Browser.lnk"
  DeleteRegKey HKCU "${UNKEY}"
  ; ulubione i dane przeglądania zostają
SectionEnd
