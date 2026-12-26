$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Rust build failed' }
    $pack = Start-Process -FilePath "$PSScriptRoot/target/release/thumbmatic-setup.exe" -ArgumentList '--pack' -WindowStyle Hidden -Wait -PassThru
    if ($pack.ExitCode) { throw (Get-Content target/pack-error.txt -Raw) }
    Get-Item target/release/Thumbmatic.exe
} finally { Pop-Location }
