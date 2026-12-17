; typemark Windows x64 安装程序（NSIS 3）
; 由 build-installer.sh 调用，需传入 -DVERSION / -DVERSION4 / -DCOPYRIGHT / -DSTAGE / -DOUTPUT。
; 按当前用户安装（不需要管理员权限），装到 %LOCALAPPDATA%\Programs\typemark。

!ifndef STAGE
  !error "请通过 packaging/windows/build-installer.sh 调用 makensis（缺少 -DSTAGE 等定义）"
!endif

Unicode true
!include "LogicLib.nsh"
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!define PRODUCT_NAME "typemark"
!define PRODUCT_EXE "typemark.exe"
!define PRODUCT_PUBLISHER "fuqiangnian"
!define PRODUCT_URL "https://gitee.com/limbooh/typemark"
!define PRODUCT_PROGID "Typemark.Markdown"
!define PRODUCT_UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_NAME}"
!define PRODUCT_CAPS_KEY "Software\${PRODUCT_NAME}\Capabilities"

Name "${PRODUCT_NAME} ${VERSION}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT_NAME}"
; 升级安装时沿用上次的安装目录
InstallDirRegKey HKCU "${PRODUCT_UNINST_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
BrandingText "${PRODUCT_NAME} ${VERSION}"

!define MUI_ICON "${STAGE}/typemark.ico"
!define MUI_UNICON "${STAGE}/typemark.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${PRODUCT_EXE}"

VIProductVersion "${VERSION4}"
VIAddVersionKey "ProductName" "${PRODUCT_NAME}"
VIAddVersionKey "FileDescription" "${PRODUCT_NAME} Setup"
VIAddVersionKey "CompanyName" "${PRODUCT_PUBLISHER}"
VIAddVersionKey "FileVersion" "${VERSION4}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "OriginalFilename" "typemark-v${VERSION}-windows-x64-setup.exe"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${STAGE}/LICENSE"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

LangString SecAssocName ${LANG_SIMPCHINESE} "关联 Markdown 文件（.md / .markdown）"
LangString SecAssocName ${LANG_ENGLISH} "Associate Markdown files (.md / .markdown)"
LangString SecAssocDesc ${LANG_SIMPCHINESE} "把 typemark 加入 .md / .markdown 的“打开方式”列表。不改动默认程序：如需设为默认，请在系统设置的“默认应用”里选择"
LangString SecAssocDesc ${LANG_ENGLISH} "Add typemark to the 'Open with' list for .md / .markdown files. The default program is left alone; to make it the default, pick it in system settings"
LangString SecDesktopName ${LANG_SIMPCHINESE} "创建桌面快捷方式"
LangString SecDesktopName ${LANG_ENGLISH} "Create a desktop shortcut"
LangString SecDesktopDesc ${LANG_SIMPCHINESE} "在桌面上创建 typemark 的快捷方式"
LangString SecDesktopDesc ${LANG_ENGLISH} "Add a typemark shortcut to the desktop"
LangString FileDesc ${LANG_SIMPCHINESE} "Markdown 文档"
LangString FileDesc ${LANG_ENGLISH} "Markdown document"
LangString ShortcutDesc ${LANG_SIMPCHINESE} "Markdown 阅读器（Live Preview）"
LangString ShortcutDesc ${LANG_ENGLISH} "Markdown reader with Live Preview"
LangString AppRunning ${LANG_SIMPCHINESE} "typemark 正在运行。请先关闭它，再点“重试”继续；点“取消”退出安装程序。"
LangString AppRunning ${LANG_ENGLISH} "typemark is running. Close it, then click Retry to continue or Cancel to quit."
LangString un.AppRunning ${LANG_SIMPCHINESE} "typemark 正在运行。请先关闭它，再点“重试”继续；点“取消”退出卸载程序。"
LangString un.AppRunning ${LANG_ENGLISH} "typemark is running. Close it, then click Retry to continue or Cancel to quit."
LangString NotX64 ${LANG_SIMPCHINESE} "typemark 需要 64 位 Windows。"
LangString NotX64 ${LANG_ENGLISH} "typemark requires 64-bit Windows."

Section "${PRODUCT_NAME}" SecApp
    SectionIn RO
    Call EnsureNotRunning

    SetOutPath "$INSTDIR"
    File "${STAGE}/${PRODUCT_EXE}"
    File "${STAGE}/LICENSE"
    File "${STAGE}/使用说明-Windows.txt"
    ; 着色器必须放在 exe 旁边的 src\platform\windows\ 里，启动时按这个相对路径读取
    SetOutPath "$INSTDIR\src\platform\windows"
    File "${STAGE}/src/platform/windows/*.hlsl"
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\uninstall.exe"

    CreateShortcut "$SMPROGRAMS\${PRODUCT_NAME}.lnk" "$INSTDIR\${PRODUCT_EXE}" "" "" 0 SW_SHOWNORMAL "" "$(ShortcutDesc)"

    ; 登记到系统的“应用和功能”列表
    ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
    IntOp $0 $0 + 350
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "DisplayName" "${PRODUCT_NAME}"
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "Publisher" "${PRODUCT_PUBLISHER}"
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "DisplayIcon" "$INSTDIR\${PRODUCT_EXE}"
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegStr SHCTX "${PRODUCT_UNINST_KEY}" "URLInfoAbout" "${PRODUCT_URL}"
    WriteRegDWORD SHCTX "${PRODUCT_UNINST_KEY}" "NoModify" 1
    WriteRegDWORD SHCTX "${PRODUCT_UNINST_KEY}" "NoRepair" 1
    WriteRegDWORD SHCTX "${PRODUCT_UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "$(SecAssocName)" SecAssoc
    ; 只登记到“打开方式”，不接管默认程序
    WriteRegStr SHCTX "Software\Classes\${PRODUCT_PROGID}" "" "$(FileDesc)"
    WriteRegStr SHCTX "Software\Classes\${PRODUCT_PROGID}" "FriendlyAppName" "${PRODUCT_NAME}"
    WriteRegStr SHCTX "Software\Classes\${PRODUCT_PROGID}\DefaultIcon" "" "$INSTDIR\${PRODUCT_EXE},0"
    WriteRegStr SHCTX "Software\Classes\${PRODUCT_PROGID}\shell\open\command" "" '"$INSTDIR\${PRODUCT_EXE}" "%1"'
    WriteRegStr SHCTX "Software\Classes\.md\OpenWithProgIds" "${PRODUCT_PROGID}" ""
    WriteRegStr SHCTX "Software\Classes\.markdown\OpenWithProgIds" "${PRODUCT_PROGID}" ""
    ; 登记应用能力，typemark 才会出现在系统“默认应用”列表里供用户选择
    WriteRegStr SHCTX "Software\RegisteredApplications" "${PRODUCT_NAME}" "${PRODUCT_CAPS_KEY}"
    WriteRegStr SHCTX "${PRODUCT_CAPS_KEY}" "ApplicationName" "${PRODUCT_NAME}"
    WriteRegStr SHCTX "${PRODUCT_CAPS_KEY}" "ApplicationDescription" "$(ShortcutDesc)"
    WriteRegStr SHCTX "${PRODUCT_CAPS_KEY}" "ApplicationIcon" "$INSTDIR\${PRODUCT_EXE},0"
    WriteRegStr SHCTX "${PRODUCT_CAPS_KEY}\FileAssociations" ".md" "${PRODUCT_PROGID}"
    WriteRegStr SHCTX "${PRODUCT_CAPS_KEY}\FileAssociations" ".markdown" "${PRODUCT_PROGID}"
SectionEnd

Section /o "$(SecDesktopName)" SecDesktop
    SetOutPath "$INSTDIR"
    CreateShortcut "$DESKTOP\${PRODUCT_NAME}.lnk" "$INSTDIR\${PRODUCT_EXE}" "" "" 0 SW_SHOWNORMAL "" "$(ShortcutDesc)"
SectionEnd

Section "Uninstall"
    Call un.EnsureNotRunning

    Delete "$SMPROGRAMS\${PRODUCT_NAME}.lnk"
    Delete "$DESKTOP\${PRODUCT_NAME}.lnk"

    ; 撤销文件关联登记
    DeleteRegValue SHCTX "Software\RegisteredApplications" "${PRODUCT_NAME}"
    DeleteRegKey SHCTX "${PRODUCT_CAPS_KEY}"
    DeleteRegKey /ifempty SHCTX "Software\${PRODUCT_NAME}"
    DeleteRegValue SHCTX "Software\Classes\.md\OpenWithProgIds" "${PRODUCT_PROGID}"
    DeleteRegValue SHCTX "Software\Classes\.markdown\OpenWithProgIds" "${PRODUCT_PROGID}"
    DeleteRegKey /ifempty SHCTX "Software\Classes\.md\OpenWithProgIds"
    DeleteRegKey /ifempty SHCTX "Software\Classes\.markdown\OpenWithProgIds"
    DeleteRegKey /ifempty SHCTX "Software\Classes\.md"
    DeleteRegKey /ifempty SHCTX "Software\Classes\.markdown"
    DeleteRegKey SHCTX "Software\Classes\${PRODUCT_PROGID}"

    ; 只删安装器放进去的文件：不碰用户放进安装目录的其他内容，也不碰用户的配置文件
    Delete "$INSTDIR\src\platform\windows\*.hlsl"
    RMDir "$INSTDIR\src\platform\windows"
    RMDir "$INSTDIR\src\platform"
    RMDir "$INSTDIR\src"
    Delete "$INSTDIR\${PRODUCT_EXE}"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\使用说明-Windows.txt"

    DeleteRegKey SHCTX "${PRODUCT_UNINST_KEY}"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
SectionEnd

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP|MB_OK "$(NotX64)" /SD IDOK
        SetErrorLevel 2
        Abort
    ${EndIf}
    SetRegView 64
FunctionEnd

Function un.onInit
    SetRegView 64
FunctionEnd

; typemark 还在运行时安装/卸载覆盖不了文件：先请求它正常关闭，稍后仍在运行就询问；静默模式下直接强制结束
!macro EnsureNotRunning UN
Function ${UN}EnsureNotRunning
    ; taskkill 不带 /F 是请求正常关闭；返回 128 表示没有这个进程
    ExecWait '"$SYSDIR\taskkill.exe" /IM ${PRODUCT_EXE}' $0
    ${If} $0 != 0
        Return
    ${EndIf}
    check:
    Sleep 1500
    ExecWait '"$SYSDIR\taskkill.exe" /IM ${PRODUCT_EXE}' $0
    ${If} $0 != 0
        Return
    ${EndIf}
    IfSilent force_kill
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(${UN}AppRunning)" /SD IDCANCEL IDRETRY check IDCANCEL quit
    force_kill:
    ExecWait '"$SYSDIR\taskkill.exe" /F /IM ${PRODUCT_EXE}' $0
    Sleep 500
    Return
    quit:
    SetErrorLevel 2
    Quit
FunctionEnd
!macroend
!insertmacro EnsureNotRunning ""
!insertmacro EnsureNotRunning "un."

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${SecAssoc} $(SecAssocDesc)
    !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} $(SecDesktopDesc)
!insertmacro MUI_FUNCTION_DESCRIPTION_END
