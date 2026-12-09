$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$database = Join-Path (Get-Location) 'data/test.sqlite'
if (-not (Test-Path $database)) {
    python scripts/import-postgres-to-sqlite.py
    if ($LASTEXITCODE -ne 0) {
        throw 'SQLite import failed'
    }
}
$config = Join-Path (Get-Location) 'data/test-config.json'
if (-not (Test-Path $config)) {
    $settings = @{
        database = @{
            driver = 'sqlite'
            sqlite_path = $database
        }
        images = @{
            type = 'local'
            path = (Join-Path (Get-Location) 'data/files')
        }
        backup = @{
            type = 'local'
            path = (Join-Path (Get-Location) 'data/backups')
        }
    }
    [IO.File]::WriteAllText($config, ($settings | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
}
$exe = Join-Path (Get-Location) 'build/windows/HomeStore.exe'
if (-not (Test-Path $exe) -or -not (Test-Path (Join-Path (Split-Path $exe) "data/frontend/index.html"))) {
    python scripts/build-portable.py --os windows
    if ($LASTEXITCODE -ne 0) {
        throw 'Build failed'
    }
}
& $exe -config $config -console
