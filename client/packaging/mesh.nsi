; Mesh 安装包：只做安装与卸载，升级仍走双槽 + version.json + 签名包那条链路。
; 参数全部由 installer.ps1 通过 /D 传入，脚本本身不带版本号与路径。

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!ifndef VERSION
  !error "缺少 /DVERSION"
!endif
!ifndef VERSION4
  !error "缺少 /DVERSION4"
!endif
!ifndef STAGE
  !error "缺少 /DSTAGE"
!endif
!ifndef OUTFILE
  !error "缺少 /DOUTFILE"
!endif

!define APP_NAME "Mesh"
!define APP_VENDOR "hiromuraki"
!define APP_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Mesh"
!define TASK_NAME "Mesh Client"

Name "${APP_NAME}"
OutFile "${OUTFILE}"
; 装在 Program Files 下：整条祖先链对普通用户不可写，安装根不必再套 ACL。
InstallDir "$PROGRAMFILES64\${APP_VENDOR}\mesh"
RequestExecutionLevel admin
; 系统级 DPI 感知：不做的话 125%/150% 缩放下整个界面被位图放大，字是糊的。
; 不声明 PerMonitorV2——NSIS 的控件不会响应 WM_DPICHANGED，跨屏拖动反而会错位。
ManifestDPIAware true
ManifestDPIAwareness "system"
SetCompressor /SOLID lzma
SetCompressorDictSize 32

VIProductVersion "${VERSION4}"
VIAddVersionKey /LANG=2052 "ProductName" "Mesh"
VIAddVersionKey /LANG=2052 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=2052 "FileDescription" "Mesh 安装程序"
VIAddVersionKey /LANG=2052 "FileVersion" "${VERSION4}"
VIAddVersionKey /LANG=2052 "CompanyName" "hiromuraki"
VIAddVersionKey /LANG=2052 "LegalCopyright" "hiromuraki"

!define MUI_ABORTWARNING
; 图标相对本文件定位：本地出包与 CI 用的是同一份 checkout。
!define MUI_ICON "${__FILEDIR__}\..\crates\launcher\assets\icon.ico"
!define MUI_UNICON "${MUI_ICON}"
!define MUI_FINISHPAGE_NOREBOOTSUPPORT
!define MUI_FINISHPAGE_TITLE "Mesh 安装程序结束"
!define MUI_FINISHPAGE_TEXT "Mesh 已经成功安装到本机。$\r$\n$\r$\n可以从开始菜单启动 Mesh。$\r$\n$\r$\n点击「完成(F)」关闭安装程序。"
!define MUI_WELCOMEPAGE_TITLE "欢迎使用 Mesh 安装程序"
!define MUI_WELCOMEPAGE_TEXT "此程序将引导你完成 Mesh 的安装。$\r$\n$\r$\nMesh 将安装到 $PROGRAMFILES64\hiromuraki\mesh。$\r$\n$\r$\n点击「下一步(N)」继续。"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

; 正在运行的映像删不掉、也覆盖不了，所以安装与卸载都要先确认它们退出了。
;
; 判据是「输出以双引号开头」：tasklist 找不到目标时照样往 stdout 打一行
; "INFO: No tasks are running which match the specified criteria."，按非空判断
; 会把每一次安装都当成「客户端正在运行」。CSV 模式下有进程时行才以引号开头。
!macro FailIfRunning image
  nsExec::ExecToStack 'tasklist /FI "IMAGENAME eq ${image}" /FO CSV /NH'
  Pop $0
  Pop $1
  StrCpy $2 $1 1
  ${If} $2 == '"'
    MessageBox MB_ICONSTOP "Mesh 客户端正在运行，请先在托盘菜单退出，再重新运行本程序。"
    Abort
  ${EndIf}
!macroend

Function CheckNotRunning
  !insertmacro FailIfRunning "mesh-client.exe"
  !insertmacro FailIfRunning "easytier-core.exe"
  !insertmacro FailIfRunning "mesh.exe"
FunctionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Mesh 只提供 64 位版本。"
    Abort
  ${EndIf}
  SetRegView 64
  Call CheckNotRunning
FunctionEnd

Function un.onInit
  SetRegView 64
  Call un.CheckNotRunning
FunctionEnd

Function un.CheckNotRunning
  !insertmacro FailIfRunning "mesh-client.exe"
  !insertmacro FailIfRunning "easytier-core.exe"
FunctionEnd

Section "安装" SecInstall
  SetShellVarContext all
  SetRegView 64
  ; 槽的有效性是「目录与清单是同一个集合」：只覆盖不清理，旧版本的残留文件会让新槽失效。
  RMDir /r "$INSTDIR\bin\alice"
  RMDir /r "$INSTDIR\bin\bob"
  ; 安装包只带 alice：另一个槽里的自更新版本由这次安装作废，装上的是包里这一版。
  SetOutPath "$INSTDIR"
  File "${STAGE}\mesh.exe"
  SetOutPath "$INSTDIR\bin\alice"
  File /r "${STAGE}\alice\*.*"
  SetOutPath "$INSTDIR"
  FileOpen $0 "$INSTDIR\bin\current" w
  FileWrite $0 "alice$\r$\n"
  FileClose $0
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\Mesh"
  CreateShortcut "$SMPROGRAMS\Mesh\Mesh.lnk" "$INSTDIR\mesh.exe" "" "$INSTDIR\mesh.exe" 0
  CreateShortcut "$SMPROGRAMS\Mesh\卸载 Mesh.lnk" "$INSTDIR\Uninstall.exe"

  WriteRegStr HKLM "${APP_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKLM "${APP_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${APP_KEY}" "Publisher" "${APP_VENDOR}"
  WriteRegStr HKLM "${APP_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${APP_KEY}" "DisplayIcon" "$INSTDIR\mesh.exe"
  WriteRegStr HKLM "${APP_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "${APP_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKLM "${APP_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${APP_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  SetRegView 64
  ; 开机自启是计划任务里的一条，指向的就是这个目录：留着会在以后每次登录时拉起一个已删除的程序。
  nsExec::ExecToStack 'schtasks /Query /TN "${TASK_NAME}"'
  Pop $0
  ${If} $0 == "0"
    nsExec::ExecToStack 'schtasks /Delete /TN "${TASK_NAME}" /F'
    Pop $0
    Pop $1
  ${EndIf}

  Delete "$SMPROGRAMS\Mesh\Mesh.lnk"
  Delete "$SMPROGRAMS\Mesh\卸载 Mesh.lnk"
  RMDir "$SMPROGRAMS\Mesh"
  DeleteRegKey HKLM "${APP_KEY}"

  ; 数据根不删：身份与配置在那里，重装或换位置之后设备仍然是同一台。
  RMDir /r "$INSTDIR\bin"
  Delete "$INSTDIR\launcher.json"
  Delete "$INSTDIR\mesh.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd

Function un.onUninstSuccess
  HideWindow
  MessageBox MB_ICONINFORMATION "Mesh 已卸载。$\r$\n$\r$\n身份、配置与日志保留在 %LOCALAPPDATA%\hiromuraki\mesh，需要彻底清除时手动删除那个目录。"
FunctionEnd
