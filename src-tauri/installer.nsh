; Removes only what Packet Link itself adds for the current user when these options are switched on.
!macro NSIS_HOOK_PREUNINSTALL
  Delete "$SENDTO\Packet Link.lnk"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "PacketLink"
!macroend
