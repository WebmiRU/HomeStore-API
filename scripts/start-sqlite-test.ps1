$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$database = Join-Path (Get-Location) 'data/test.sqlite'
if (-not (Test-Path $database)) {
    python scripts/import-postgres-to-sqlite.py
    if ($LASTEXITCODE -ne 0) { throw 'SQLite import failed' }
}
$env:HOMESTORE_DSN = ([System.Uri]::new($database)).AbsoluteUri + '?_pragma=foreign_keys(1)&_pragma=busy_timeout(5000)'
$exe = Join-Path (Get-Location) 'build/HomeStore.exe'
if (Test-Path $exe) {
    & $exe -db sqlite -files data/files -listen 127.0.0.1:8081
} else {
    Write-Host 'No portable executable found. Building with embedded UI...'
    python scripts/build-portable.py --os windows
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
    & $exe -db sqlite -files data/files -listen 127.0.0.1:8081
}
