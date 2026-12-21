; Installer hooks for Twinfold (bundle.windows.nsis.installerHooks).

; When Twinfold updates itself, it starts this installer and then closes. Closing can
; take a few seconds, and if the installer checks for a running Twinfold too soon it
; can't shut the closing copy down and stops with "Failed to kill Twinfold". So in an
; update, wait for Twinfold to finish closing (up to 20 seconds), and only then end
; any copy that's still running. Installs you start yourself still ask first.
!macro NSIS_HOOK_PREINSTALL
  ${If} $UpdateMode = 1
    DetailPrint "Waiting for Twinfold to close..."
    nsExec::Exec `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$exe = '$INSTDIR\${MAINBINARYNAME}.exe'; $$running = { @(Get-Process -Name '${MAINBINARYNAME}' -ErrorAction SilentlyContinue | Where-Object { $$_.Path -eq $$exe }) }; $$p = & $$running; if ($$p) { $$p | Wait-Process -Timeout 20 -ErrorAction SilentlyContinue; & $$running | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 1 }"`
    Pop $0
  ${EndIf}
!macroend

; Keep the install-directory registry key used by earlier builds. Only change
; the publisher shown in Windows Settings > Apps.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UNINSTKEY}" "Publisher" "Nimloft"
!macroend
