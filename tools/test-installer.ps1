param([Parameter(Mandatory)][string]$WorkDirectory)
$ErrorActionPreference = 'Stop'
$package = (Resolve-Path "$PSScriptRoot\..\dist\ReactivePoe2Checker-Setup.exe").Path
$root = Join-Path $WorkDirectory "Reactive Setup Test $([guid]::NewGuid().ToString('N'))"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Izarych.ReactivePoe2Checker_is1'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Reactive PoE2 Checker.lnk'
if ((Test-Path $key) -or (Test-Path $shortcut)) { throw 'Use a clean Windows profile for the installer test' }

function Run-Setup([string]$exe, [string[]]$options) {
    $arguments = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/SP-', '/NORESTART') + $options
    $process = Start-Process -FilePath $exe -ArgumentList $arguments -PassThru -Wait
    if ($process.ExitCode) { throw "$exe failed: $($process.ExitCode)" }
}

$config = Join-Path $root 'settings.json'
$app = Join-Path $root 'ReactivePoe2Checker.exe'
$uninstall = Join-Path $root 'unins000.exe'
try {
    Run-Setup $package @("/DIR=`"$root`"")
    if (!(Test-Path $key) -or !(Test-Path $shortcut) -or !(Test-Path $uninstall)) { throw 'Missing Windows integration' }
    if (Test-Path $config) { throw 'Installer must not bundle settings' }
    $version = python -c "import tomllib; print(tomllib.load(open('Cargo.toml', 'rb'))['package']['version'])"
    if ((Get-ItemProperty $key).DisplayVersion -ne $version) { throw 'Incorrect installed version' }
    $hash = (Get-FileHash "$PSScriptRoot\..\dist\ReactivePoe2Checker.exe").Hash
    if ((Get-FileHash $app).Hash -ne $hash) { throw 'Installed EXE differs from build' }
    Set-Content -LiteralPath $config -Encoding ASCII -Value '{"league":"Standard","autostart":false}'
    $configHash = (Get-FileHash $config).Hash
    New-Item -ItemType Directory -Path "$root\market\cache" -Force | Out-Null
    Set-Content -LiteralPath "$root\market\cache\checked" -Value 'test'
    Remove-Item -LiteralPath "$root\market\index.json"
    Run-Setup $package @("/DIR=`"$root`"")
    if (!(Test-Path "$root\market\index.json") -or !(Test-Path "$root\market\ring.gz")) { throw 'Missing price data' }
    if (!(Test-Path "$root\market\feature_importances_index.gz") -or !(Test-Path "$root\market\craft_oracle_affix_catalog.gz")) { throw 'Missing modifier data' }
    if (!(Test-Path "$root\market\cache\checked")) { throw 'Upgrade cleared the price cache' }
    if ((Get-FileHash $config).Hash -ne $configHash) { throw 'Upgrade overwrote the settings' }
} finally {
    if (Test-Path $uninstall) { Run-Setup $uninstall @() }
}
if ((Test-Path $app) -or (Test-Path $key) -or (Test-Path $shortcut)) { throw 'Uninstall left application files or registration behind' }
if ((Get-FileHash $config).Hash -ne $configHash) { throw 'Uninstall removed the settings' }
Remove-Item -LiteralPath $config
[IO.Directory]::Delete($root)
Write-Host 'Windows installation, upgrade, settings preservation and removal verified.'
