@echo off
REM ---------------------------------------------------------------------
REM Double-click-to-connect shortcut for Remote Access.
REM
REM What this does: launches the already-installed app with the client's
REM "Connect" form pre-filled and submitted automatically -- the exact
REM same connect_to_remote call clicking Connect by hand makes. It does
REM NOT start hosting, does NOT change the host's "require approval"
REM setting, and does NOT touch anything on the machine you're connecting
REM TO -- that machine's passcode check and (if enabled) its
REM connection-approval prompt apply exactly as if you'd typed the address
REM and passcode into the form yourself.
REM
REM Edit the two values below, and the .exe path if you've installed
REM somewhere other than the default per-user location.
REM ---------------------------------------------------------------------

set HOST_ADDRESS=192.168.1.10:7878
set HOST_PASSCODE=123456

REM %~dp0 = the folder this .bat file is in. Works unmodified if you keep
REM this file next to RemoteAccess.exe; otherwise replace the next line
REM with the full path, e.g.
REM   "%LOCALAPPDATA%\RemoteAccess\RemoteAccess.exe"
"%~dp0RemoteAccess.exe" --connect "%HOST_ADDRESS%" --passcode "%HOST_PASSCODE%"

REM ---------------------------------------------------------------------
REM Reusable variant: instead of hardcoding values above, accept them as
REM arguments to this script (myconnect.bat 192.168.1.10:7878 123456) --
REM comment the two `set` lines and the launch line above out, and
REM uncomment the two lines below.
REM ---------------------------------------------------------------------
REM "%~dp0RemoteAccess.exe" --connect "%1" --passcode "%2"

REM A note on the passcode above: it's plaintext in this file, but sessions
REM regenerate their passcode every time hosting (re)starts (see the main
REM README's security model), so a copy of this file left lying around
REM stops working the next time the host restarts hosting -- it's not a
REM standing credential. For an always-valid shortcut to a machine you
REM manage long-term, that's a different, higher-trust setup (see
REM README > Unattended access) than what a passcode-in-a-file gives you.
