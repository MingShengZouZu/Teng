<#
.SYNOPSIS
    一键测试、构建并同步 誊 (Teng) Release 绿色便携发行包到 dist\。
.DESCRIPTION
    1. 自动规避低完整性磁盘目录，将 CARGO_TARGET_DIR 指向 $env:USERPROFILE\.cargo\target-teng
    2. 在无 UAC 模式下运行 Rust 核心库单元测试 (cargo test --release --lib)
    3. 校验全部前端原生 ES Modules 语法（若环境安装了 node）
    4. 以默认 UAC requireAdministrator 模式编译 Release 版 teng.exe
    5. 同步 teng.exe、flac.exe、libFLAC.dll 到 dist\（不覆盖 dist\output\ 中的用户成品）
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$SkipCliCheck
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TargetDir = Join-Path $env:USERPROFILE ".cargo\target-teng"
$DistDir = Join-Path $RepoRoot "dist"

$env:CARGO_TARGET_DIR = $TargetDir
Push-Location $RepoRoot

try {
    Write-Host "==> [1/4] CARGO_TARGET_DIR = $TargetDir" -ForegroundColor Cyan

    if (-not $SkipTests) {
        Write-Host "==> [2/4] Running Rust unit tests (TENG_NO_UAC=1)..." -ForegroundColor Cyan
        $env:TENG_NO_UAC = "1"
        cargo test --release --lib
        if ($LASTEXITCODE -ne 0) { throw "Rust unit tests failed." }
        Remove-Item Env:TENG_NO_UAC -ErrorAction SilentlyContinue

        if (Get-Command node -ErrorAction SilentlyContinue) {
            Write-Host "==> Checking frontend ES modules syntax..." -ForegroundColor Cyan
            Get-ChildItem (Join-Path $RepoRoot "frontend\js\*.js") | ForEach-Object {
                $raw = Get-Content $_.FullName -Raw -Encoding UTF8
                $raw | node --input-type=module --check
                if ($LASTEXITCODE -ne 0) { throw "Frontend syntax error in $($_.Name)" }
            }
        }
    } else {
        Write-Host "==> [2/4] Skipped tests (-SkipTests)." -ForegroundColor Yellow
    }

    if (-not $SkipCliCheck) {
        Write-Host "==> Checking teng-cli compilation..." -ForegroundColor Cyan
        cargo check --release --bin teng-cli
        if ($LASTEXITCODE -ne 0) { throw "teng-cli check failed." }
    }

    Write-Host "==> [3/4] Building Release teng.exe (with UAC manifest & icon)..." -ForegroundColor Cyan
    Remove-Item Env:TENG_NO_UAC -ErrorAction SilentlyContinue
    cargo build --release --bin teng
    if ($LASTEXITCODE -ne 0) { throw "Release build failed." }

    Write-Host "==> [4/4] Syncing portable bundle to dist\..." -ForegroundColor Cyan
    New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $DistDir "output") | Out-Null

    $BuiltExe = Join-Path $TargetDir "release\teng.exe"
    Copy-Item -Path $BuiltExe -Destination (Join-Path $DistDir "teng.exe") -Force

    $hasExternalFlac = $false
    foreach ($binFile in @("flac.exe", "libFLAC.dll")) {
        $srcBin = Join-Path $RepoRoot "bin\$binFile"
        if (Test-Path $srcBin) {
            Copy-Item -Path $srcBin -Destination (Join-Path $DistDir $binFile) -Force
            if ($binFile -eq "flac.exe") { $hasExternalFlac = $true }
        }
    }

    $info = Get-Item (Join-Path $DistDir "teng.exe")
    Write-Host ("==> Done! dist\teng.exe ({0:N2} MB, {1})" -f ($info.Length / 1MB), $info.LastWriteTime) -ForegroundColor Green
    if (-not $hasExternalFlac) {
        Write-Host "    Note: bin\flac.exe not bundled (MIT open-source build). App will use built-in Rust flacenc unless user places flac.exe alongside teng.exe or in PATH." -ForegroundColor Yellow
    }
} finally {
    Pop-Location
}
