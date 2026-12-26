$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Rust build failed' }
    $gs = Join-Path $PSScriptRoot 'target/ghostscript'
    $compiler = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
    & $compiler /nologo /platform:x64 /target:winexe /win32icon:Thumbmatic.ico /optimize+ /out:target/release/Thumbmatic.Settings.exe /resource:Thumbmatic.ico,Thumbmatic.ico Thumbmatic.cs
    if ($LASTEXITCODE) { throw 'Settings app build failed' }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $payload = Join-Path $PSScriptRoot 'target/release/payload.zip'
    $stream = [IO.File]::Create($payload)
    try {
        $zip = [IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Create)
        $files = [ordered]@{
            'Thumbmatic.exe' = 'target/release/Thumbmatic.Settings.exe'
            'preview_provider.dll' = 'target/release/preview_provider.dll'
            'rust-document-preview.exe' = 'target/release/rust-document-preview.exe'
            'Ghostscript/bin/gsdll64.dll' = "$gs/bin/gsdll64.dll"
            'Ghostscript/bin/gswin64c.exe' = "$gs/bin/gswin64c.exe"
            'Ghostscript/doc/COPYING' = "$gs/doc/COPYING"
        }
        foreach ($entry in $files.GetEnumerator()) {
            $source = (Resolve-Path -LiteralPath $entry.Value).Path
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$source,$entry.Key,[IO.Compression.CompressionLevel]::Optimal)
        }
    } finally {
        if ($zip) { $zip.Dispose() }
        $stream.Dispose()
    }
    & $compiler /nologo /platform:x64 /target:winexe /win32icon:Thumbmatic.ico /optimize+ /reference:System.IO.Compression.dll /out:target/release/Thumbmatic.exe "/resource:$payload,payload" Setup.cs
    if ($LASTEXITCODE) { throw 'Installer build failed' }
    Remove-Item -LiteralPath $payload
} finally { Pop-Location }
