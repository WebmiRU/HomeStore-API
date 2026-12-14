# Exercise installer, shortcuts, upgrade and retained user data on an isolated
# Windows CI runner. /S skips the graphical pages, both optional sections
# retain their default checked states.
param([Parameter(Mandatory=$true)][string]$Installer)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:TEMP ('HomeStore-install-smoke-' + [Guid]::NewGuid().ToString('N'))
$setup = (Resolve-Path $Installer).Path
$hashFile = $setup + '.sha256'
if (-not (Test-Path -LiteralPath $hashFile)) { throw 'Installer SHA-256 file missing' }
$expectedHash = ((Get-Content -LiteralPath $hashFile -Raw).Trim() -split '\s+')[0]
if ((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash -ne $expectedHash) { throw 'Installer hash mismatch' }
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'HomeStore.lnk'
$startup = Join-Path ([Environment]::GetFolderPath('Startup')) 'HomeStore.lnk'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'HomeStore.lnk'
$reg = 'HKCU:\Software\HomeStore'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$unreg = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore'
function Test-HomeStoreAutostart {
    if (-not (Test-Path -LiteralPath $run)) { return $false }
    $key = Get-Item -LiteralPath $run
    try { return $key.GetValueNames() -contains 'HomeStore' }
    finally { $key.Close() }
}
if ((Test-Path $reg) -or (Test-Path $unreg) -or (Test-HomeStoreAutostart) -or (Test-Path $desktop) -or (Test-Path $startup) -or (Test-Path $menu)) {
    throw 'Refusing to overwrite an existing HomeStore installation or shortcut'
}
# Explorer can store an 8.3 path in a shell link. Compare resolved long
# paths, not the spelling of an otherwise valid path.
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class HomeStoreSmokePath {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern uint GetLongPathName(string path, StringBuilder buffer, uint size);
}
'@
function Normalize-ExistingPath([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw "Shortcut target missing: $Path" }
    $buffer = [System.Text.StringBuilder]::new(32768)
    $length = [HomeStoreSmokePath]::GetLongPathName([IO.Path]::GetFullPath($Path), $buffer, [uint32]$buffer.Capacity)
    if ($length -eq 0 -or $length -ge $buffer.Capacity) { throw "Cannot normalize path: $Path" }
    return $buffer.ToString()
}
function Install-Test {
    $p = Start-Process -FilePath $setup -ArgumentList @('/S', ('/D=' + $root)) -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Installer exit code $($p.ExitCode)" }
    if (-not (Test-Path (Join-Path $root 'HomeStore.exe'))) { throw 'Installed EXE missing' }
    if (-not (Test-Path (Join-Path $root 'data/frontend/index.html'))) { throw 'Installed SPA missing' }
    if (-not (Test-Path (Join-Path $root 'data/fonts/robotocondensedb.z'))) { throw 'Installed PDF fonts missing' }
    if (-not (Test-Path $desktop) -or -not (Test-Path $menu)) { throw 'Default shortcuts missing' }
    if (Test-Path $startup) { throw 'Obsolete startup shortcut exists' }
    if ((Get-ItemPropertyValue $run HomeStore) -ne ('"'+(Join-Path $root 'HomeStore.exe')+'" -background')) { throw 'Incorrect HKCU autostart' }
    $shell = New-Object -ComObject WScript.Shell
    $expected = Normalize-ExistingPath (Join-Path $root 'HomeStore.exe')
    foreach ($shortcut in @($desktop, $menu)) {
        $actual = $shell.CreateShortcut($shortcut).TargetPath
        Write-Host "Shortcut $shortcut -> $actual (expected $expected)"
        if ((Normalize-ExistingPath $actual) -ne $expected) {
            throw "Launcher target mismatch: $actual vs $expected"
        }
    }
}
$server=$null
try {
    Install-Test
    $listener=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $listener.Start();$port=$listener.LocalEndpoint.Port;$listener.Stop()
    $url="http://127.0.0.1:$port"
    $server=Start-Process -FilePath (Join-Path $root 'HomeStore.exe') -ArgumentList @('--background','--port',"$port") -WorkingDirectory $root -PassThru
    $health=$null
    for($i=0;$i -lt 100;$i++){
        if($server.HasExited){throw "Installed application exited: $($server.ExitCode)"}
        try{
            if(-not (Test-Path (Join-Path $root 'config.json'))){
                $wizard=Invoke-RestMethod "$url/api/setup" -TimeoutSec 2
                if($wizard.required){
                    $done=Invoke-RestMethod "$url/api/setup" -Method Post -ContentType 'application/json' -Body '{"locale":"ru","single_user_mode":true,"database":"sqlite","storage":"local"}' -TimeoutSec 30
                    if(-not $done.ok){throw 'Initial setup failed'}
                }
            }
            $health=Invoke-RestMethod "$url/api/health" -TimeoutSec 2;break
        }catch{Start-Sleep -Milliseconds 200}
    }
    if($health.status -ne 'ok'){throw 'Installed application did not start'}
    if ((Get-ItemPropertyValue $unreg DisplayVersion) -ne $health.version) { throw 'Installer version does not match running executable' }
    $expectedNumeric = (($health.version -split '-', 2)[0] + '.0')
    foreach ($file in @($setup, (Join-Path $root 'HomeStore.exe'))) {
        $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($file)
        if ($info.FileVersion -cne $health.version -or $info.ProductVersion -cne $health.version) {
            throw "Version strings do not match build identity: $file ($($info.FileVersion), $($info.ProductVersion))"
        }
        $fixedFile = "$($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart).$($info.FilePrivatePart)"
        $fixedProduct = "$($info.ProductMajorPart).$($info.ProductMinorPart).$($info.ProductBuildPart).$($info.ProductPrivatePart)"
        if ($fixedFile -ne $expectedNumeric -or $fixedProduct -ne $expectedNumeric) {
            throw "Numeric PE version mismatch: $file ($fixedFile, $fixedProduct)"
        }
    }
    # A duplicate background launch exits without replacing the active server.
    $duplicate=Start-Process -FilePath (Join-Path $root 'HomeStore.exe') -ArgumentList @('--background','--port',"$port") -WorkingDirectory $root -Wait -PassThru
    if($duplicate.ExitCode -ne 0 -or $server.HasExited){throw 'Duplicate background launch failed'}
    if((Invoke-RestMethod "$url/api/health").status -ne 'ok'){throw 'Original server was replaced'}
    $item=Invoke-RestMethod "$url/api/item" -Method Post -ContentType 'application/json' -Body '{"title":"Installer smoke item","quantity":2}'
    if(-not $item.data.payload.id){throw 'Cannot create item'}
    # Verify real application assets and backup archives, not just a sentinel.
    $svgPath=Join-Path $root 'smoke-upload.svg'
    [IO.File]::WriteAllText($svgPath,'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1L15 15"/></svg>')
    $image=Invoke-RestMethod "$url/api/image/item/$($item.data.payload.id)" -Method Post -Form @{file=(Get-Item -LiteralPath $svgPath)}
    if(-not $image.data.url){throw 'Image upload failed'}
    $imagePath=Join-Path (Join-Path $root 'data/files') ($image.data.url.Substring('/files/'.Length))
    $imageHash=(Get-FileHash -LiteralPath $imagePath).Hash
    Remove-Item -LiteralPath $svgPath
    $backup=Invoke-RestMethod "$url/api/system/backups" -Method Post -ContentType 'application/json' -Body '{"include_images":true,"include_config":true,"include_db_credentials":false,"include_s3_credentials":false}' -TimeoutSec 60
    if(-not $backup.name){throw 'Cannot create backup'}
    $backupPath=Join-Path (Join-Path $root 'data/backups') $backup.name
    $backupHash=(Get-FileHash -LiteralPath $backupPath).Hash
    $localeDir=Join-Path $root 'data/locales'
    New-Item -ItemType Directory -Force -Path $localeDir | Out-Null
    $localePath=Join-Path $localeDir 'ru.json'
    [IO.File]::WriteAllText($localePath,'{"setup.title":"Installer smoke locale"}')
    $localeHash=(Get-FileHash -LiteralPath $localePath).Hash
    function Assert-UserAssets {
        if((Get-FileHash -LiteralPath $imagePath).Hash -ne $imageHash){throw 'Original image changed'}
        if((Get-FileHash -LiteralPath $backupPath).Hash -ne $backupHash){throw 'Backup archive changed'}
        if((Get-FileHash -LiteralPath $localePath).Hash -ne $localeHash){throw 'User localization changed'}
    }
    $config=Join-Path $root 'config.json'
    $db=Join-Path $root 'data/database.sqlite'
    $configHash=(Get-FileHash $config).Hash
    $sentinel = Join-Path $root 'data/preserve.txt'
    [IO.File]::WriteAllText($sentinel,'preserve')
    Install-Test
    if(-not $server.WaitForExit(10000)){throw 'Upgrade did not stop running app'}
    if($server.ExitCode -ne 0){throw 'Server did not exit gracefully'}
    if((Get-FileHash $config).Hash -ne $configHash){throw 'Upgrade changed configuration'}
    if ([IO.File]::ReadAllText($sentinel) -ne 'preserve') { throw 'Upgrade lost data' }
    # The installer must also stop a terminal-mode instance, without requiring
    # a visible tray or terminating an active SQLite request.
    $server=Start-Process -FilePath (Join-Path $root 'HomeStore.exe') -ArgumentList @('--console','--port',"$port") -WorkingDirectory $root -PassThru
    $health=$null
    for($i=0;$i -lt 100;$i++){
        if($server.HasExited){throw "Console application exited: $($server.ExitCode)"}
        try{$health=Invoke-RestMethod "$url/api/health" -TimeoutSec 2;break}catch{Start-Sleep -Milliseconds 200}
    }
    if($health.status -ne 'ok'){throw 'Console application did not start'}
    $stored=Invoke-RestMethod "$url/api/item/$($item.data.payload.id)"
    if($stored.data.payload.quantity -ne 2){throw 'Upgrade lost the item'}
    Assert-UserAssets
    if($stored.data.images[0].id -ne $image.data.id){throw 'Upgrade lost image association'}
    $download=Join-Path $root 'smoke-download.zip'
    Invoke-WebRequest "$url/api/system/backups/$($backup.name)" -OutFile $download
    if((Get-FileHash -LiteralPath $download).Hash -ne $backupHash){throw 'Backup download changed after upgrade'}
    Remove-Item -LiteralPath $download
    if((Invoke-RestMethod "$url/locales/ru.json").'setup.title' -ne 'Installer smoke locale'){throw 'Custom locale not served after upgrade'}
    Install-Test
    if(-not $server.WaitForExit(10000)){throw 'Upgrade did not stop terminal-mode app'}
    if($server.ExitCode -ne 0){throw 'Terminal-mode server did not exit gracefully'}
    if((Get-FileHash $config).Hash -ne $configHash){throw 'Console-mode upgrade changed configuration'}
    Assert-UserAssets
    $dbHash=(Get-FileHash $db).Hash
    $un = Join-Path $root 'Uninstall.exe'
    $p = Start-Process -FilePath $un -ArgumentList @('/S', ('_?=' + $root)) -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Uninstaller exit code $($p.ExitCode)" }
    if (Test-Path (Join-Path $root 'HomeStore.exe')) { throw 'Executable not removed' }
    if (Test-Path (Join-Path $root 'data/fonts')) { throw 'Packaged fonts not removed' }
    if ((Test-Path $desktop) -or (Test-Path $startup)) { throw 'Shortcuts not removed' }
    if ([IO.File]::ReadAllText($sentinel) -ne 'preserve') { throw 'Uninstall lost user data' }
    if(Test-HomeStoreAutostart){throw 'Uninstall left autostart'}
    if((Get-FileHash $db).Hash -ne $dbHash -or (Get-FileHash $config).Hash -ne $configHash){throw 'Uninstall changed user data'}
    Assert-UserAssets
    Write-Host 'NSIS install/upgrade/uninstall smoke passed'
} finally {
    if($server -and -not $server.HasExited){Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue}
    if (Test-HomeStoreAutostart) { Remove-ItemProperty $run HomeStore -ErrorAction SilentlyContinue }
    # These are known test-created files, never an existing installation.
    Remove-Item -LiteralPath $desktop,$startup,$menu -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $reg,'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore' -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
