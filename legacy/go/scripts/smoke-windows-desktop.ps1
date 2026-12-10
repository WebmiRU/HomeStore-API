# Verify single-instance and graceful shutdown using console mode so CI
# does not depend on Explorer or launch a real browser.
param([Parameter(Mandatory=$true)][string]$Binary)
$ErrorActionPreference = 'Stop'
$root=Join-Path $env:TEMP ('HomeStore-desktop-smoke-'+[Guid]::NewGuid().ToString('N'))
$source=(Resolve-Path $Binary).Path
New-Item -ItemType Directory -Path $root | Out-Null
$exe=Join-Path $root 'HomeStore.exe'
$server=$null
try {
    Copy-Item $source $exe
    New-Item -ItemType Directory -Path (Join-Path $root "data") | Out-Null
    Copy-Item (Join-Path (Split-Path $source) "data/fonts") (Join-Path $root "data/fonts") -Recurse
    $listener=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $listener.Start()
    $port=$listener.LocalEndpoint.Port
    $listener.Stop()
    $settings=@{listen="127.0.0.1:$port";console_colors=$false;single_user_mode=$true}
    [IO.File]::WriteAllText((Join-Path $root 'config.json'),($settings|ConvertTo-Json),[Text.UTF8Encoding]::new($false))
    $server=Start-Process -FilePath $exe -ArgumentList @('-console', '-config', ('"'+(Join-Path $root 'config.json')+'"')) -WorkingDirectory $root -PassThru -RedirectStandardOutput (Join-Path $root 'server.log') -RedirectStandardError (Join-Path $root 'server.err')
    $health=$null
    for($i=0;$i -lt 50;$i++) {
        try {$health=Invoke-RestMethod "http://127.0.0.1:$port/api/health" -TimeoutSec 2;break} catch {Start-Sleep -Milliseconds 200}
    }
    if($health.status -ne 'ok'){ Get-Content (Join-Path $root 'server.log'),(Join-Path $root 'server.err') -ErrorAction SilentlyContinue; throw 'Server not ready' }
    $again=Start-Process -FilePath $exe -ArgumentList '-background' -WorkingDirectory $root -Wait -PassThru
    if($again.ExitCode -ne 0){throw 'Duplicate background launch failed'}
    if($server.HasExited){throw 'Original instance stopped'}
    $stop=Start-Process -FilePath $exe -ArgumentList '-quit' -WorkingDirectory $root -Wait -PassThru
    if($stop.ExitCode -ne 0){throw 'Graceful stop failed'}
    if(-not $server.WaitForExit(10000)){throw 'Original process still running'}
    if($server.ExitCode -ne 0){throw "Server exit code $($server.ExitCode)"}
    Get-Content (Join-Path $root 'server.log')
    Write-Host 'Windows single-instance and graceful stop passed'
    $session = (Get-Process -Id $PID).SessionId
    if (Get-Process explorer -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session) {
        $server=Start-Process -FilePath $exe -ArgumentList '-background' -WorkingDirectory $root -PassThru
        $health=$null
        for($i=0;$i -lt 50;$i++) {
            try {$health=Invoke-RestMethod "http://127.0.0.1:$port/api/health" -TimeoutSec 2;break} catch {Start-Sleep -Milliseconds 200}
            if($server.HasExited){throw "Tray server exited: $($server.ExitCode)"}
        }
        if($health.status -ne 'ok'){throw 'Tray server not ready'}
        $stop=Start-Process -FilePath $exe -ArgumentList '-quit' -WorkingDirectory $root -Wait -PassThru
        if($stop.ExitCode -ne 0 -or -not $server.WaitForExit(10000)){throw 'Tray graceful shutdown failed'}
        if($server.ExitCode -ne 0){throw "Tray process exit code $($server.ExitCode)"}
        Write-Host 'Native interactive tray startup and shutdown passed'
    } else {
        Write-Host 'No Explorer in this CI session; graphical tray smoke skipped'
    }
} finally {
    if($server -and -not $server.HasExited){Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue}
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
