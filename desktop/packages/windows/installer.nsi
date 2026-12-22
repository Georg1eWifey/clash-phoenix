Unicode true
ManifestDPIAware true
ManifestDPIAwareness PerMonitorV2
RequestExecutionLevel admin
SetCompressor /SOLID lzma
SetCompressorDictSize 32
SetDatablockOptimize on

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include x64.nsh
!include WinVer.nsh

!define PRODUCT "Clash Phoenix"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define SERVICE "clash_verge_service"
!define SERVICE_KEY "SYSTEM\CurrentControlSet\Services\${SERVICE}"
!define CLASH_VERGE_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Clash Verge"
!define CLASH_VERGE_DATA "io.github.clash-verge-rev.clash-verge-rev"
!if "${ARCH}" == "ia32"
  !define REG_VIEW 32
!else
  !define REG_VIEW 64
!endif
!define MUI_ICON "${ASSETS}\icons\icon.ico"
!define MUI_UNICON "${ASSETS}\icons\icon.ico"
!define MUI_ABORTWARNING
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "Software\Clash Phoenix\Clash Phoenix"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Installer Language"

Name "${PRODUCT}"
OutFile "${OUTPUT}"
!if "${ARCH}" == "ia32"
  InstallDir "$PROGRAMFILES32\${PRODUCT}"
!else
  InstallDir "$PROGRAMFILES64\${PRODUCT}"
!endif
VIProductVersion "${NUMERIC_VERSION}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "${PRODUCT} Setup"
VIAddVersionKey "LegalCopyright" "Clash Phoenix contributors, GPL-3.0-only"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

Var RestartAfter
Var ServiceStart
Var ServiceRunning
Var IsUpdate

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${ASSETS}\..\LICENSE"
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchPhoenix
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "Vietnamese"
!insertmacro MUI_RESERVEFILE_LANGDLL

LangString CloseApp ${LANG_ENGLISH} "Exit Clash Phoenix from the system tray before continuing."
LangString CloseApp ${LANG_SIMPCHINESE} "请先从系统托盘退出 Clash Phoenix，然后继续。"
LangString CloseApp ${LANG_RUSSIAN} "Выйдите из Clash Phoenix через системный трей, чтобы продолжить."
LangString CloseApp ${LANG_VIETNAMESE} "Thoát Clash Phoenix từ khay hệ thống trước khi tiếp tục."
LangString Repair ${LANG_ENGLISH} "Open Clash Phoenix settings to repair the system service."
LangString Repair ${LANG_SIMPCHINESE} "请打开 Clash Phoenix 设置以修复系统服务。"
LangString Repair ${LANG_RUSSIAN} "Откройте настройки Clash Phoenix для восстановления службы."
LangString Repair ${LANG_VIETNAMESE} "Mở cài đặt Clash Phoenix để sửa dịch vụ hệ thống."
LangString RemoveService ${LANG_ENGLISH} "Clash Verge data was found for this user. If you still use Clash Verge, it needs the shared system service. Remove the service anyway?"
LangString RemoveService ${LANG_SIMPCHINESE} "检测到当前用户的 Clash Verge 数据。如果您仍在使用 Clash Verge，它需要这个共享的系统服务。仍要移除该服务吗？"
LangString RemoveService ${LANG_RUSSIAN} "Найдены данные Clash Verge этого пользователя. Если вы ещё используете Clash Verge, ему нужна общая системная служба. Всё равно удалить службу?"
LangString RemoveService ${LANG_VIETNAMESE} "Đã tìm thấy dữ liệu Clash Verge của người dùng này. Nếu bạn vẫn dùng Clash Verge, ứng dụng đó cần dịch vụ hệ thống dùng chung. Vẫn gỡ dịch vụ?"

Function .onInit
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "Clash Phoenix requires Windows 10 or later." /SD IDOK
    Abort
  ${EndIf}
  !if "${ARCH}" != "ia32"
    ${IfNot} ${RunningX64}
      Abort
    ${EndIf}
    SetRegView 64
  !endif
  SetShellVarContext all
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/P" $R1
  ${IfNot} ${Errors}
    SetSilent silent
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/R" $R1
  ${IfNot} ${Errors}
    StrCpy $RestartAfter 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/LANG=" $R1
  ${IfNot} ${Errors}
    StrCpy $LANGUAGE $R1
  ${ElseIfNot} ${Silent}
    !insertmacro MUI_LANGDLL_DISPLAY
  ${EndIf}
FunctionEnd

Function LaunchPhoenix
  ; Delegate launch to the user's desktop rather than running the UI elevated.
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\clash-phoenix.exe"'
FunctionEnd

Function un.onInit
  !if "${ARCH}" != "ia32"
    SetRegView 64
  !endif
  SetShellVarContext all
  !insertmacro MUI_UNGETLANGUAGE
FunctionEnd

!macro RequireClosed
  StrCpy $2 0
  waitForExit:
    IfFileExists "$INSTDIR\clash-phoenix.exe" 0 readyToInstall
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\clash-phoenix.exe", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
    ${If} $0 != -1
      System::Call 'kernel32::CloseHandle(p r0)'
      Goto readyToInstall
    ${EndIf}
    IntOp $2 $2 + 1
    IntCmp $2 40 promptClose 0 promptClose
    Sleep 200
    Goto waitForExit
  promptClose:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(CloseApp)" /SD IDCANCEL IDRETRY waitForExit
    Abort
  readyToInstall:
!macroend

!macro RegisterScheme scheme
  WriteRegStr HKLM "Software\Classes\${scheme}" "" "URL:Clash Phoenix"
  WriteRegStr HKLM "Software\Classes\${scheme}" "URL Protocol" ""
  WriteRegStr HKLM "Software\Classes\${scheme}\DefaultIcon" "" '"$INSTDIR\clash-phoenix.exe",0'
  WriteRegStr HKLM "Software\Classes\${scheme}\shell\open\command" "" '"$INSTDIR\clash-phoenix.exe" "%1"'
!macroend

!macro RemoveScheme root scheme
  ReadRegStr $0 ${root} "Software\Classes\${scheme}\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\clash-phoenix.exe" "%1"'
    DeleteRegKey ${root} "Software\Classes\${scheme}"
  ${EndIf}
!macroend

!macro FindClashVergeKey root view
  ${If} $1 == 0
    SetRegView ${view}
    ReadRegStr $0 ${root} "${CLASH_VERGE_KEY}" "UninstallString"
    ${If} $0 != ""
      StrCpy $1 1
    ${EndIf}
  ${EndIf}
!macroend

; Sets $1 to 1 while Clash Verge is installed or running, because it uses the same service.
!macro DetectClashVerge
  StrCpy $1 0
  !insertmacro FindClashVergeKey HKLM 64
  !insertmacro FindClashVergeKey HKLM 32
  !insertmacro FindClashVergeKey HKCU 64
  !insertmacro FindClashVergeKey HKCU 32
  SetRegView ${REG_VIEW}
  ${If} $1 == 0
    nsExec::ExecToStack '"$SYSDIR\cmd.exe" /D /S /C ""$SYSDIR\tasklist.exe" /NH /FI "IMAGENAME eq clash-verge.exe" | "$SYSDIR\find.exe" /I "clash-verge.exe""'
    Pop $0
    Pop $2
    ; find reports 1 only when nothing matched; a failed check must not cost the client its service.
    ${If} $0 != 1
      StrCpy $1 1
    ${EndIf}
  ${EndIf}
!macroend

; Another copy of Phoenix may own the task, so remove it only while it starts this one.
!macro RemoveLogonTask name
  nsExec::ExecToStack '"$SYSDIR\cmd.exe" /D /S /C ""$SYSDIR\schtasks.exe" /Query /TN "${name}" /XML | "$SYSDIR\find.exe" /I "$INSTDIR\clash-phoenix.exe""'
  Pop $0
  Pop $2
  ${If} $0 == 0
    nsExec::ExecToLog '"$SYSDIR\schtasks.exe" /Delete /F /TN "${name}"'
    Pop $0
  ${EndIf}
!macroend

Section "Clash Phoenix"
  !insertmacro RequireClosed
  !insertmacro DetectClashVerge
  ReadRegDWORD $ServiceStart HKLM "${SERVICE_KEY}" "Start"
  ; Reinstalling the shared service would stop the core it may be running for Clash Verge.
  ${If} $1 == 1
    StrCpy $ServiceStart ""
  ${EndIf}
  StrCpy $ServiceRunning 0
  ${If} $ServiceStart != ""
    System::Call 'advapi32::OpenSCManagerW(p 0, p 0, i 1) p.r0'
    ${If} $0 != 0
      System::Call 'advapi32::OpenServiceW(p r0, w "${SERVICE}", i 4) p.r1'
      ${If} $1 != 0
        System::Alloc 28
        Pop $2
        System::Call 'advapi32::QueryServiceStatus(p r1, p r2) i.r3'
        ${If} $3 != 0
          System::Call '*$2(i, i.r4)'
          ${If} $4 == 4
            StrCpy $ServiceRunning 1
          ${EndIf}
        ${EndIf}
        System::Free $2
        System::Call 'advapi32::CloseServiceHandle(p r1)'
      ${EndIf}
      System::Call 'advapi32::CloseServiceHandle(p r0)'
    ${EndIf}
  ${EndIf}

  SetOutPath "$INSTDIR"
  File "${STAGE}\clash-phoenix.exe"
  File "${STAGE}\verge-mihomo.exe"
  SetOutPath "$INSTDIR\resources\licenses"
  File "/oname=Clash-Phoenix.txt" "${ASSETS}\..\LICENSE"
  File "/oname=Maple-Mono.txt" "${ASSETS}\assets\fonts\MapleMono-LICENSE.txt"
  File "/oname=Material-Icons.txt" "${ASSETS}\assets\material\LICENSE"
  SetOutPath "$INSTDIR\resources"
  File "${STAGE}\resources\ASN.mmdb"
  File "${STAGE}\resources\Country.mmdb"
  File "${STAGE}\resources\geoip.dat"
  File "${STAGE}\resources\geosite.dat"
  File "${STAGE}\resources\enableLoopback.exe"
  File "${STAGE}\resources\clash-verge-service.exe"
  File "${STAGE}\resources\clash-verge-service-install.exe"
  File "${STAGE}\resources\clash-verge-service-uninstall.exe"
  SetOutPath "$INSTDIR"
  ${If} $ServiceStart != ""
    nsExec::ExecToLog '"$INSTDIR\resources\clash-verge-service-install.exe" --install-service --install-core "$INSTDIR\verge-mihomo.exe" --sha256 "${MIHOMO_SHA256}"'
    Pop $0
    ${If} $0 == 0
      ${If} $ServiceStart == 3
        nsExec::ExecToLog '"$SYSDIR\sc.exe" config "${SERVICE}" start= demand'
        Pop $0
      ${ElseIf} $ServiceStart == 4
        nsExec::ExecToLog '"$SYSDIR\sc.exe" config "${SERVICE}" start= disabled'
        Pop $0
      ${EndIf}
      ${If} $ServiceRunning == 0
        nsExec::ExecToLog '"$SYSDIR\sc.exe" stop "${SERVICE}"'
        Pop $1
      ${EndIf}
    ${EndIf}
    ${If} $0 != 0
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(Repair)" /SD IDOK
      SetErrorLevel 2
    ${EndIf}
  ${EndIf}

  ReadRegStr $0 HKCR "clash\shell\open\command" ""
  ${If} $0 == ""
    !insertmacro RegisterScheme "clash"
  ${EndIf}
  !insertmacro RegisterScheme "clash-phoenix"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "Publisher" "Clash Phoenix"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayIcon" '"$INSTDIR\clash-phoenix.exe",0'
  WriteRegStr HKLM "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "EstimatedSize" $0
  CreateShortcut "$SMPROGRAMS\Clash Phoenix.lnk" "$INSTDIR\clash-phoenix.exe"
  ${If} $IsUpdate != 1
    CreateShortcut "$DESKTOP\Clash Phoenix.lnk" "$INSTDIR\clash-phoenix.exe"
  ${EndIf}
SectionEnd

Function .onInstSuccess
  ${If} $RestartAfter == 1
    Call LaunchPhoenix
  ${EndIf}
FunctionEnd

Section "Uninstall"
  !insertmacro RequireClosed
  !insertmacro DetectClashVerge
  ReadRegDWORD $0 HKLM "${SERVICE_KEY}" "Start"
  ${If} $0 != ""
  ${AndIf} $1 == 0
    ; A copy of Clash Verge that is neither registered nor open only shows in its data.
    SetShellVarContext current
    ${If} ${FileExists} "$APPDATA\${CLASH_VERGE_DATA}\*.*"
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(RemoveService)" /SD IDNO IDYES +2
      StrCpy $1 1
    ${EndIf}
    SetShellVarContext all
    ${If} $1 == 0
      nsExec::ExecToLog '"$INSTDIR\resources\clash-verge-service-uninstall.exe"'
      Pop $0
      ${If} $0 != 0
        Abort
      ${EndIf}
    ${EndIf}
  ${EndIf}
  !insertmacro RemoveScheme HKLM "clash"
  !insertmacro RemoveScheme HKLM "clash-phoenix"
  !insertmacro RemoveScheme HKCU "clash"
  !insertmacro RemoveScheme HKCU "clash-phoenix"
  !insertmacro RemoveLogonTask "Clash Phoenix"
  !insertmacro RemoveLogonTask "Clash Phoenix (Admin)"
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Clash Phoenix Auto Launch"
  ${If} $0 == '"$INSTDIR\clash-phoenix.exe"'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Clash Phoenix Auto Launch"
  ${EndIf}
  DeleteRegKey HKLM "${UNINSTALL_KEY}"
  Delete "$SMPROGRAMS\Clash Phoenix.lnk"
  Delete "$DESKTOP\Clash Phoenix.lnk"
  Delete "$INSTDIR\clash-phoenix.exe"
  Delete "$INSTDIR\verge-mihomo.exe"
  Delete "$INSTDIR\resources\licenses\Clash-Phoenix.txt"
  Delete "$INSTDIR\resources\licenses\Maple-Mono.txt"
  Delete "$INSTDIR\resources\licenses\Material-Icons.txt"
  RMDir "$INSTDIR\resources\licenses"
  Delete "$INSTDIR\resources\ASN.mmdb"
  Delete "$INSTDIR\resources\Country.mmdb"
  Delete "$INSTDIR\resources\geoip.dat"
  Delete "$INSTDIR\resources\geosite.dat"
  Delete "$INSTDIR\resources\enableLoopback.exe"
  Delete "$INSTDIR\resources\clash-verge-service.exe"
  Delete "$INSTDIR\resources\clash-verge-service-install.exe"
  Delete "$INSTDIR\resources\clash-verge-service-uninstall.exe"
  RMDir "$INSTDIR\resources"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
