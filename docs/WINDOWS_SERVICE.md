# Windows service (native)

HomeStore.exe detects whether Windows SCM started it and automatically uses
its service host. No wrapper, Windows-specific UI, or service installer is
included yet. Interactive launch is unchanged. The compiled static frontend must be installed at data/frontend beside HomeStore.exe.

Run these commands in an elevated PowerShell from the final installation
directory (not a temporary build folder). Use a dedicated writable directory
and restrict its ACL to the intended user, administrators and service account.

```powershell
$exe = (Resolve-Path .\HomeStore.exe).Path
$config = Join-Path (Split-Path $exe) 'config.json'
New-Service -Name HomeStore -BinaryPathName ('"' + $exe + '" -config "' + $config + '"') -DisplayName 'HomeStore' -StartupType Automatic
Start-Service HomeStore
Get-Service HomeStore
Stop-Service HomeStore
sc.exe delete HomeStore
```

The example uses Windows' default LocalSystem account for manual testing.
For a production installation choose a restricted service account and grant
only required access to program files, configuration, database and logs.
Do not start a second console server on the same address/port.

Service logs: data/logs/homestore-service.log next to the configuration.
This is append-only for now. Stop/shutdown cancels the shared server context,
waits for HTTP shutdown and closes storage/database handles. SCM receives
start-pending, running and stop-pending states. No service registration is
performed by HomeStore.exe itself. Tray integration is not implemented.

Installer plan (deferred): NSIS, service selected by default, desktop shortcut
to http://127.0.0.1:8081 selected by default, ordinary startup option selected
by default but enabled only when service is not selected. No installer build
until explicitly requested.
