param([switch]$VerifyOnline)
$ErrorActionPreference = 'Stop'
$savedPath = $env:PATH
Push-Location $PSScriptRoot
try {
    $env:PATH = "$PSScriptRoot\.tools\bin;$HOME\.cargo\bin;$savedPath"
    if (!(Test-Path 'market\index.json') -or !(Test-Path 'market\feature_importances_index.gz') -or
        !(Test-Path 'market\craft_oracle_affix_catalog.gz') -or
        !(Select-String -Path 'market\index.json' -SimpleMatch '"divine_rates"' -Quiet)) {
        python tools\prices.py
        if ($LASTEXITCODE) { throw 'Market snapshot failed' }
    }

    cargo fmt --all -- --check
    if ($LASTEXITCODE) { throw 'Formatting check failed' }
    cargo clippy --release --locked --all-targets -- -D warnings
    if ($LASTEXITCODE) { throw 'Clippy failed' }
    cargo test --release --locked
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo test --release --locked _snapshot -- --ignored
    if ($LASTEXITCODE) { throw 'Market snapshot test failed' }
    if ($VerifyOnline) {
        cargo test --release --locked live_league_and_quotes -- --ignored
        if ($LASTEXITCODE) { throw 'POE2 Scout integration test failed' }
        cargo test --release --locked live_trade_search -- --ignored --nocapture
        if ($LASTEXITCODE) { throw 'Trade integration test failed' }
    }
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Build failed' }
    New-Item 'dist\market' -ItemType Directory -Force | Out-Null
    Copy-Item 'target\release\reactive-poe2-checker.exe' 'dist\ReactivePoe2Checker.exe'
    python tools\embed_icon.py dist\ReactivePoe2Checker.exe
    if ($LASTEXITCODE) { throw 'Icon update failed' }
    Copy-Item 'market\*.gz','market\index.json' 'dist\market'
    Copy-Item 'data\NOTICE.txt' 'dist'
    & "$PSScriptRoot\tools\installer.ps1"
} finally {
    $env:PATH = $savedPath
    Pop-Location
}
