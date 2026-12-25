; The Windows installer: one file, no admin rights, installed for you only.
;   makensis -DVERSION=0.9.0 -DEXE=path\to\seadive.exe -DAPP=path\to\seadive-app.exe -DOUT=SeaDive-Setup.exe packaging\windows.nsi
; It uses the same folder as install.ps1, so either one can update the other.
Unicode true
Target amd64-unicode
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\SeaDive"

Name "SeaDive"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\SeaDive"
InstallDirRegKey HKCU "Software\SeaDive" "Folder"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "SeaDive ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "SeaDive"
VIAddVersionKey "FileDescription" "SeaDive installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT or Apache-2.0"

!define MUI_ICON "seadive.ico"
!define MUI_UNICON "seadive.ico"
!define MUI_ABORTWARNING
!define MUI_DIRECTORYPAGE_TEXT_TOP "A new SeaDive keeps its settings, voices and memory in this folder too. Choose another drive if C is full."
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Open SeaDive now"
!define MUI_FINISHPAGE_RUN_FUNCTION Open
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function Open
  ExecShell "open" "$SMPROGRAMS\SeaDive.lnk"
FunctionEnd

; An older SeaDive is updated where it is, also when install.ps1 put it there.
Var Old
Function .onInit
  ReadRegStr $0 HKCU "Software\SeaDive" "Folder"
  StrCpy $Old $0
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Environment" "SEADIVE_HOME"
    ${If} $0 != ""
      ${GetParent} $0 $1
      ${If} ${FileExists} "$1\bin\seadive.exe"
        StrCpy $Old "$1"
        ${If} $INSTDIR == "$LOCALAPPDATA\SeaDive"
          StrCpy $INSTDIR $1
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
FunctionEnd

; The person's PATH can be longer than an NSIS text, so Windows' own tool edits it.
; The folder goes in through the environment: a name like O'Brien would end the quote.
!macro PATH_EDIT CODE
  System::Call 'kernel32::SetEnvironmentVariable(t "SD_BIN", t "$INSTDIR\bin")'
  System::Call 'kernel32::SetEnvironmentVariable(t "SD_OLD", t "$Old\bin")'
  nsExec::Exec `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$b=$$env:SD_BIN; $$p=@([Environment]::GetEnvironmentVariable('Path','User') -split ';' | Where-Object { $$_ -and $$_ -ne $$b -and $$_ -ne $$env:SD_OLD }); ${CODE}; [Environment]::SetEnvironmentVariable('Path', ($$p -join ';'), 'User')"`
  Pop $0
!macroend

Section
  SetOutPath "$INSTDIR\bin"
  ; A running program can be renamed but not overwritten.
  Delete "$INSTDIR\bin\seadive.exe.old"
  ${If} ${FileExists} "$INSTDIR\bin\seadive.exe"
    ClearErrors
    Rename "$INSTDIR\bin\seadive.exe" "$INSTDIR\bin\seadive.exe.old"
    ${If} ${Errors}
      MessageBox MB_ICONEXCLAMATION|MB_OK "SeaDive is still open. Close it and run the installer again." /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
  File "/oname=seadive.exe" "${EXE}"
  ; It may be running; then the old one stays, it only starts the program next to it.
  SetOverwrite try
  File "/oname=seadive-app.exe" "${APP}"
  SetOverwrite on
  ClearErrors
  Delete "$INSTDIR\bin\seadive.exe.old"
  ${If} ${Errors}
    MessageBox MB_ICONINFORMATION|MB_OK "SeaDive is still open in its old version. Close its window and start it again to use the new one." /SD IDOK
  ${EndIf}
  SetOutPath "$INSTDIR"
  File "seadive.ico"
  File "..\seadive.example.toml"
  File "..\LICENSE-MIT"
  File "..\LICENSE-APACHE"
  File "..\NOTICE"

  ; Settings made before stay where they are.
  ReadRegStr $1 HKCU "Environment" "SEADIVE_HOME"
  ; A SeaDive used without an installer kept them in the usual Windows places.
  ${If} $1 == ""
  ${AndIfNot} ${FileExists} "$APPDATA\seadive\config.toml"
  ${AndIfNot} ${FileExists} "$LOCALAPPDATA\seadive\token"
    ${IfNot} ${FileExists} "$INSTDIR\data\*.*"
      CreateDirectory "$INSTDIR\data"
      WriteRegStr HKCU "Software\SeaDive" "MadeData" "$INSTDIR\data"
    ${EndIf}
    WriteRegStr HKCU "Environment" "SEADIVE_HOME" "$INSTDIR\data"
    System::Call 'kernel32::SetEnvironmentVariable(t "SEADIVE_HOME", t "$INSTDIR\data")'
    SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=2000
  ${EndIf}

  CreateShortcut "$SMPROGRAMS\SeaDive.lnk" "$INSTDIR\bin\seadive-app.exe" "" "$INSTDIR\seadive.ico" 0 SW_SHOWNORMAL "" "Open SeaDive"
  CreateShortcut "$DESKTOP\SeaDive.lnk" "$INSTDIR\bin\seadive-app.exe" "" "$INSTDIR\seadive.ico" 0 SW_SHOWNORMAL "" "Open SeaDive"
  !insertmacro PATH_EDIT "$$p+=$$b"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\SeaDive" "Folder" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "DisplayName" "SeaDive"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\seadive.ico"
  WriteRegStr HKCU "${KEY}" "Publisher" "SeaDive (open source)"
  WriteRegStr HKCU "${KEY}" "URLInfoAbout" "https://github.com/qasimrazamalik-coder/seadive"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  ClearErrors
  Delete "$INSTDIR\bin\seadive.exe.old"
  Delete "$INSTDIR\bin\seadive.exe"
  Delete "$INSTDIR\bin\seadive-app.exe"
  ${If} ${Errors}
    MessageBox MB_ICONEXCLAMATION|MB_OK "SeaDive is still open. Close it and uninstall again." /SD IDOK
    Abort
  ${EndIf}
  RMDir "$INSTDIR\bin"
  Delete "$INSTDIR\seadive.ico"
  Delete "$INSTDIR\seadive.example.toml"
  Delete "$INSTDIR\LICENSE-MIT"
  Delete "$INSTDIR\LICENSE-APACHE"
  Delete "$INSTDIR\NOTICE"
  Delete "$SMPROGRAMS\SeaDive.lnk"
  Delete "$DESKTOP\SeaDive.lnk"
  !insertmacro PATH_EDIT "$$null"

  ; Only the data folder this installer made, and only when the person says so.
  ReadRegStr $1 HKCU "Software\SeaDive" "MadeData"
  ${If} $1 == "$INSTDIR\data"
    ${If} ${FileExists} "$INSTDIR\data\*.*"
      MessageBox MB_ICONQUESTION|MB_YESNO|MB_DEFBUTTON2 "Also delete your SeaDive settings, saved passwords, memory and voices? This cannot be undone." /SD IDNO IDNO keep
      RMDir /r "$INSTDIR\data"
    ${EndIf}
    DeleteRegValue HKCU "Environment" "SEADIVE_HOME"
    keep:
  ${EndIf}
  DeleteRegKey HKCU "${KEY}"
  DeleteRegKey HKCU "Software\SeaDive"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
