!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'sc.exe stop "cn.moncn.singbox.tun-helper"'
  nsExec::ExecToLog 'sc.exe delete "cn.moncn.singbox.tun-helper"'
  RMDir /r "$COMMONAPPDATA\cn.moncn.singbox"
!macroend
