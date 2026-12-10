# Exercise installer, shortcuts, upgrade and retained user data on an isolated
# Windows CI runner. /S skips the graphical pages, both optional sections
# retain their default checked states.
param([Parameter(Mandatory=$true)][string]$Installer)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:TEMP ('HomeStore-install-smoke-' + [Guid]::NewGuid().ToString('N'))
$setup = (Resolve-Path $Installer).Path
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'HomeStore.lnk'
$startup = Join-Path ([Environment]::GetFolderPath('Startup')) 'HomeStore.lnk'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'HomeStore.lnk'
$reg = 'HKCU:\Software\HomeStore'
if ((Test-Path $reg) -or (Test-Path $desktop) -or (Test-Path $startup) -or (Test-Path $menu)) {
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
    if (-not (Test-Path $desktop) -or -not (Test-Path $startup)) { throw 'Default shortcuts missing' }
    $shell = New-Object -ComObject WScript.Shell
    if ($shell.CreateShortcut($startup).Arguments -ne '-background') { throw 'Startup is not silent' }
    $expected = Normalize-ExistingPath (Join-Path $root 'HomeStore.exe')
    foreach ($shortcut in @($desktop, $startup, $menu)) {
        $actual = $shell.CreateShortcut($shortcut).TargetPath
        Write-Host "Shortcut $shortcut -> $actual (expected $expected)"
        if ((Normalize-ExistingPath $actual) -ne $expected) {
            throw "Launcher target mismatch: $actual vs $expected"
        }
    }
}
try {
    Install-Test
    $sentinel = Join-Path $root 'data/preserve.txt'
    [IO.File]::WriteAllText($sentinel,'preserve')
    Install-Test
    if ([IO.File]::ReadAllText($sentinel) -ne 'preserve') { throw 'Upgrade lost data' }
    $un = Join-Path $root 'Uninstall.exe'
    $p = Start-Process -FilePath $un -ArgumentList @('/S', ('_?=' + $root)) -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Uninstaller exit code $($p.ExitCode)" }
    if (Test-Path (Join-Path $root 'HomeStore.exe')) { throw 'Executable not removed' }
    if (Test-Path (Join-Path $root 'data/fonts')) { throw 'Packaged fonts not removed' }
    if ((Test-Path $desktop) -or (Test-Path $startup)) { throw 'Shortcuts not removed' }
    if ([IO.File]::ReadAllText($sentinel) -ne 'preserve') { throw 'Uninstall lost user data' }
    Write-Host 'NSIS install/upgrade/uninstall smoke passed'
} finally {
    # These are known test-created files, never an existing installation.
    Remove-Item -LiteralPath $desktop,$startup,$menu -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $reg,'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HomeStore' -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
