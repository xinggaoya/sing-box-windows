; sing-box-windows 卸载钩子：卸载（非升级）时注销 Windows 启动器服务
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --launcher-service-uninstall --sid current --if-registered'
  ${EndIf}
!macroend
