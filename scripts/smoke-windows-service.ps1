param(
    [Parameter(Mandatory = $true)]
    [string]$Binary
)

$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('homestore-service-smoke-' + [Guid]::NewGuid().ToString('N'))
$source = (Resolve-Path $Binary).Path
$service = 'HomeStore'
if (Get-Service -Name $service -ErrorAction SilentlyContinue) {
    throw 'Refusing to overwrite an existing HomeStore service'
}
$registered = $false
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $exe = Join-Path $root 'HomeStore.exe'
    Copy-Item $source $exe
    $data = Join-Path $root 'data'
    New-Item -ItemType Directory -Path $data | Out-Null
    Copy-Item (Join-Path (Split-Path $source) 'data/frontend') $data -Recurse
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $listener.Stop()
    $config = Join-Path $root 'config.json'
    $settings = @{ listen = "127.0.0.1:$port"; console_colors = $false; single_user_mode = $true }
    [IO.File]::WriteAllText($config, ($settings | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
    New-Service -Name $service -BinaryPathName ('"' + $exe + '" -config "' + $config + '"') -StartupType Manual | Out-Null
    $registered = $true
    for ($i = 0; $i -lt 2; $i++) {
        Start-Service -Name $service
        (Get-Service $service).WaitForStatus('Running', [TimeSpan]::FromSeconds(60))
        $health = $null
        for ($j = 0; $j -lt 30; $j++) {
            try {
                $health = Invoke-RestMethod "http://127.0.0.1:$port/api/health" -TimeoutSec 2
                break
            } catch {
                Start-Sleep -Seconds 1
            }
        }
        if ($health.status -ne 'ok') { throw 'Service HTTP endpoint unavailable' }
        $html = Invoke-WebRequest "http://127.0.0.1:$port/" -UseBasicParsing
        if ($html.Content -notmatch '/_nuxt/') { throw 'Service frontend missing' }
        Stop-Service -Name $service
        (Get-Service $service).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(40))
    }
    $log = Join-Path $root 'data/logs/homestore-service.log'
    if (-not (Test-Path $log)) { throw 'Service log missing' }
    Get-Content $log
    if ((Select-String -Path $log -Pattern 'HomeStore stopped').Count -lt 2) {
        throw 'Service did not finish graceful shutdown twice'
    }
    Write-Host 'Windows SCM start/stop/restart smoke passed'
} finally {
    if ($registered) {
        Stop-Service -Name $service -ErrorAction SilentlyContinue
        sc.exe delete $service | Out-Host
    }
    if (Test-Path (Join-Path $root 'data/logs/homestore-service.log')) {
        Get-Content (Join-Path $root 'data/logs/homestore-service.log')
    }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
