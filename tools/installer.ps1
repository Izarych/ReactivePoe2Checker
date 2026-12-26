$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$compilerDir = Join-Path $root '.tools\inno-7.1.1'
$iscc = Join-Path $compilerDir 'ISCC.exe'
if (!(Test-Path $iscc)) {
    $uri = 'https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe'
    $sha256 = '8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0'
    $bootstrap = Join-Path $root '.tools\innosetup-7.1.1-x64.exe'
    New-Item (Split-Path $bootstrap) -ItemType Directory -Force | Out-Null
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $bootstrap
        if ((Get-FileHash $bootstrap -Algorithm SHA256).Hash -ne $sha256) { throw 'Compiler checksum mismatch' }
        $argsList = @('/CURRENTUSER', '/PORTABLE=1', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/DIR=`"$compilerDir`"")
        $setup = Start-Process -FilePath $bootstrap -ArgumentList $argsList -Wait -PassThru
        if ($setup.ExitCode -ne 0) { throw "Inno Setup install failed: $($setup.ExitCode)" }
    } finally {
        Remove-Item -LiteralPath $bootstrap -Force -ErrorAction SilentlyContinue
    }
}
$version = python -c "import tomllib; print(tomllib.load(open('Cargo.toml', 'rb'))['package']['version'])"
if ($LASTEXITCODE -or $version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable version in Cargo.toml' }
& $iscc /Qp "/DVersion=$version" "$PSScriptRoot\installer.iss"
if ($LASTEXITCODE) { throw 'Setup build failed' }
$file = Get-Item "$root\dist\ReactivePoe2Checker-Setup.exe"
Write-Host "Built $($file.FullName) v$version; SHA-256: $((Get-FileHash $file.FullName).Hash)"
