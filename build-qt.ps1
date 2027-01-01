# Build from the repository's locked dependencies, preserving existing user files.
param([switch]$ReleaseZip)

$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $qt = if ($env:QT_ROOT) { $env:QT_ROOT } else { '.qt' }
    if (!(Test-Path "$qt/bin/Qt6Widgets.dll")) {
        throw 'Set QT_ROOT to the Qt 6.12.0 MSVC x64 installation directory.'
    }
    cargo build --release --locked --target-dir target
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }
    $files = [ordered]@{
        'DataSynchronizer.exe' = 'target/release/DataSynchronizer.exe'
        'Qt6Core.dll' = "$qt/bin/Qt6Core.dll"
        'Qt6Gui.dll' = "$qt/bin/Qt6Gui.dll"
        'Qt6Widgets.dll' = "$qt/bin/Qt6Widgets.dll"
        'platforms/qwindows.dll' = "$qt/plugins/platforms/qwindows.dll"
        'styles/qmodernwindowsstyle.dll' = "$qt/plugins/styles/qmodernwindowsstyle.dll"
    }
    if (!$ReleaseZip) {
        foreach ($name in $files.Keys) {
            New-Item -ItemType Directory -Force (Split-Path "dist/$name") | Out-Null
            Copy-Item -LiteralPath $files[$name] -Destination "dist/$name"
        }
        Get-FileHash dist/DataSynchronizer.exe
        return
    }

    # Only include declared runtime files. dist may also contain private user data.
    New-Item -ItemType Directory -Force dist | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $path = Join-Path $PSScriptRoot 'dist/DataSynchronizer-windows-x64.zip'
    $zip = [IO.Compression.ZipArchive]::new([IO.File]::Create($path), 'Create')
    try {
        foreach ($name in $files.Keys) {
            $source = (Resolve-Path -LiteralPath $files[$name]).Path
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $source, $name) | Out-Null
        }
        foreach ($name in 'LICENSE', 'licenses/Qt.txt', 'licenses/LGPL-3.0-only.txt', 'licenses/GPL-3.0-only.txt') {
            $source = Join-Path $PSScriptRoot $name
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $source, $name) | Out-Null
        }
    } finally {
        $zip.Dispose()
    }
    Get-FileHash $path
} finally {
    Pop-Location
}
