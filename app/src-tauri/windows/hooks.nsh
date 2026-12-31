; Run by the NSIS installer. Everything is per-user (HKCU), so no admin prompt.
; Each line must stay under NSIS's string limit (NSIS_MAX_STRLEN, 1024
; characters): a longer command is cut short when the installer runs, without
; any error. A test in app/src-tauri/src/lib.rs checks it.

; Chrome and Edge keep `contextflow-browser-host.exe` running while the
; extension is connected, and Windows won't let a running program's file be
; replaced or deleted. Stop the copy that runs from this install folder (only
; that one: a development build elsewhere is left alone). It is safe: the
; extension reconnects within a minute and starts the new one.
;
; The installer is a 32-bit program, so it gets the 32-bit PowerShell, which
; can't read a 64-bit program's path through Get-Process (it comes back empty).
; WMI (Get-CimInstance) reports the path either way, so match on that.
!macro CF_STOP_BROWSER_HOST
  ; Pass $INSTDIR via an environment variable so usernames containing apostrophes
  ; or wildcard characters (e.g. O'Connor, [1]) can never break or inject into
  ; the PowerShell command, and require a trailing backslash so sibling folders
  ; like `ContextFlow2` never match.
  System::Call 'kernel32::SetEnvironmentVariableW(w "CF_INSTDIR", w "$INSTDIR") i .r0'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$dir = [System.IO.Path]::GetFullPath($$env:CF_INSTDIR).TrimEnd('\') + '\'; $$find = { Get-CimInstance Win32_Process | Where-Object { $$_.Name -eq 'contextflow-browser-host.exe' -and $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$dir, [System.StringComparison]::OrdinalIgnoreCase) } }; & $$find | Invoke-CimMethod -MethodName Terminate | Out-Null; for ($$i = 0; $$i -lt 20; $$i++) { if (-not (& $$find)) { break }; Start-Sleep -Milliseconds 150 }"`
  Pop $0
!macroend

; The command-line programs get their own folder, `$INSTDIR\bin`, and only that
; folder goes on PATH: the install folder also holds the app and its
; uninstaller, which must not become commands. The three are copied together
; because each looks for the other two beside itself.
!macro CF_COPY_BIN
  CreateDirectory "$INSTDIR\bin"
  CopyFiles /SILENT "$INSTDIR\contextflow.exe" "$INSTDIR\bin"
  CopyFiles /SILENT "$INSTDIR\contextflow-launch.exe" "$INSTDIR\bin"
  CopyFiles /SILENT "$INSTDIR\contextflow-browser-host.exe" "$INSTDIR\bin"
!macroend

; Put `$INSTDIR\bin` on (CF_PATH_MODE=add) or take it off (remove) the user's
; PATH, so `contextflow` works in a new terminal. Only HKCU, no admin. The
; install folder itself is always taken off (a build before 0.1.1 put it there).
; The value is read unexpanded and written back as REG_EXPAND_SZ, so entries
; like %USERPROFILE%\bin survive; it is compared case-insensitively without a
; trailing backslash, so the folder is never added twice. Setting and clearing
; a throwaway user variable makes Windows tell Explorer that PATH changed.
!macro CF_USER_PATH MODE
  System::Call 'kernel32::SetEnvironmentVariableW(w "CF_INSTDIR", w "$INSTDIR") i .r0'
  System::Call 'kernel32::SetEnvironmentVariableW(w "CF_PATH_MODE", w "${MODE}") i .r0'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$top = [System.IO.Path]::GetFullPath($$env:CF_INSTDIR).TrimEnd('\'); $$d = $$top + '\bin'; $$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$old = [string]$$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); $$parts = @($$old -split ';' | Where-Object { $$_ -and $$_.TrimEnd('\') -ne $$d -and $$_.TrimEnd('\') -ne $$top }); if ($$env:CF_PATH_MODE -eq 'add') { $$parts += $$d }; $$new = $$parts -join ';'; if ($$new -ne $$old) { if ($$new) { $$k.SetValue('Path', $$new, 'ExpandString') } else { $$k.DeleteValue('Path', $$false) }; [Environment]::SetEnvironmentVariable('CF_PATH_REFRESH', '1', 'User'); [Environment]::SetEnvironmentVariable('CF_PATH_REFRESH', $$null, 'User') }; $$k.Close()"`
  Pop $0
!macroend

; Workspace icons on the Desktop start this install's launcher, so they stop
; working once it is gone. On uninstall they are put away in
; %APPDATA%\ContextFlow\desktop-icons (beside the workspaces, which an
; uninstall keeps too) rather than deleted, because running a newer installer
; uninstalls the old version first by default and nothing else would bring them
; back. Only per-user Desktop `.lnk` files whose target is
; `contextflow-launch.exe` inside the install folder are touched; icons saved to
; other folders are left alone.
!macro CF_PUT_AWAY_SHORTCUTS
  System::Call 'kernel32::SetEnvironmentVariableW(w "CF_INSTDIR", w "$INSTDIR") i .r0'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$top = [System.IO.Path]::GetFullPath($$env:CF_INSTDIR).TrimEnd('\') + '\'; $$keep = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'ContextFlow\desktop-icons'; $$dir = [Environment]::GetFolderPath('Desktop'); if ($$dir -and (Test-Path -LiteralPath $$dir)) { $$sh = New-Object -ComObject WScript.Shell; Get-ChildItem -LiteralPath $$dir -Filter '*.lnk' -File | ForEach-Object { try { $$t = $$sh.CreateShortcut($$_.FullName).TargetPath; if ($$t -and (Split-Path -Leaf $$t) -ieq 'contextflow-launch.exe' -and $$t.StartsWith($$top, [System.StringComparison]::OrdinalIgnoreCase)) { New-Item -ItemType Directory -Force -Path $$keep | Out-Null; Move-Item -LiteralPath $$_.FullName -Destination (Join-Path $$keep $$_.Name) -Force } } catch { } } }"`
  Pop $0
!macroend

; After installing (an upgrade, or installing again after an uninstall), put
; back on the Desktop the icons CF_PUT_AWAY_SHORTCUTS put away whose launcher is
; there again. An icon the Desktop already has a file of the same name for is
; dropped; one whose launcher isn't there (installed to another folder now)
; stays put away.
!macro CF_BRING_BACK_SHORTCUTS
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$keep = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'ContextFlow\desktop-icons'; $$dir = [Environment]::GetFolderPath('Desktop'); if ($$dir -and (Test-Path -LiteralPath $$keep) -and (Test-Path -LiteralPath $$dir)) { $$sh = New-Object -ComObject WScript.Shell; Get-ChildItem -LiteralPath $$keep -Filter '*.lnk' -File | ForEach-Object { try { $$t = $$sh.CreateShortcut($$_.FullName).TargetPath; if ($$t -and (Test-Path -LiteralPath $$t -PathType Leaf)) { $$dest = Join-Path $$dir $$_.Name; if (Test-Path -LiteralPath $$dest) { Remove-Item -LiteralPath $$_.FullName -Force } else { Move-Item -LiteralPath $$_.FullName -Destination $$dest } } } catch { } }; if (-not (Get-ChildItem -LiteralPath $$keep -Force | Select-Object -First 1)) { Remove-Item -LiteralPath $$keep -Force } }"`
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Unregister the native messaging host first so Chrome/Edge cannot respawn
  ; `contextflow-browser-host.exe` while CheckIfAppIsRunning or extraction runs;
  ; NSIS_HOOK_POSTINSTALL registers it again immediately after files are written.
  ${If} ${FileExists} "$INSTDIR\contextflow.exe"
    nsExec::Exec '"$INSTDIR\contextflow.exe" browser uninstall'
    Pop $0
  ${EndIf}
  !insertmacro CF_STOP_BROWSER_HOST
  ; Older versions shipped a separate background agent; the app does its job now.
  Delete "$INSTDIR\contextflow-agent.exe"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Register the browser host for Chrome and Edge and unpack the extension.
  ; The one manual step (Load unpacked) is still the user's.
  nsExec::Exec '"$INSTDIR\contextflow.exe" browser install'
  Pop $0
  !insertmacro CF_COPY_BIN
  !insertmacro CF_USER_PATH "add"
  !insertmacro CF_BRING_BACK_SHORTCUTS
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Tauri asks to close a running app only after this hook. Ask first, so that
  ; answering Cancel leaves everything below in place. Its own check then finds
  ; nothing running and doesn't ask again.
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  nsExec::Exec '"$INSTDIR\contextflow.exe" browser uninstall'
  Pop $0
  ; Unregistered first, so the browser can't start it again while files go.
  !insertmacro CF_STOP_BROWSER_HOST
  !insertmacro CF_USER_PATH "remove"
  ; The uninstaller only removes the files it installed, so the copies go here.
  RMDir /r "$INSTDIR\bin"
  ; The PowerShell folder hook's reports (made at run time, so not removed by
  ; the uninstaller). The hook creates the folder again when it next reports;
  ; without this the install folder is never removed.
  RMDir /r "$INSTDIR\shells"
  ; Not when the updater runs this with /UPDATE: the icons can stay.
  ${If} $UpdateMode <> 1
    !insertmacro CF_PUT_AWAY_SHORTCUTS
  ${EndIf}
!macroend
