Unicode true
Name "Code Action"
OutFile "..\dist\code-action-gpui-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Code Action GPUI"
RequestExecutionLevel user
Icon "..\..\app\src-tauri\icons\icon.ico"
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
Section
    SetOutPath "$INSTDIR"
    File "..\target\release\code-action-gpui.exe"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Code Action GPUI.lnk" "$INSTDIR\code-action-gpui.exe"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeActionGPUI" "DisplayName" "Code Action GPUI"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeActionGPUI" "UninstallString" '"$INSTDIR\uninstall.exe"'
SectionEnd
Section "Uninstall"
    Delete "$SMPROGRAMS\Code Action GPUI.lnk"
    Delete "$INSTDIR\code-action-gpui.exe"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeActionGPUI"
SectionEnd
