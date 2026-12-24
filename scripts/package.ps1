<#
.SYNOPSIS
    把小纸条打包成 Windows 安装程序（setup.exe）。

.DESCRIPTION
    用法：
        scripts\package.cmd 1.2.0
        scripts\package.ps1 -Version 1.2.0

    不传版本号时，使用 Cargo.toml 里当前的版本号。
    传入版本号时会把 Cargo.toml 的 package.version 更新为该版本号，再编译 release，
    最后用 Inno Setup 生成 dist\LittleNotes-Setup-<版本号>.exe。

    需要本机已安装 Inno Setup（ISCC.exe）。脚本会自动在常见安装位置查找；
    也可以用环境变量 ISCC 指定 ISCC.exe 的完整路径。
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [string]$Version,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$cargoToml = Join-Path $root 'Cargo.toml'
$issPath = Join-Path $root 'installer\xiaozhitiao.iss'
$exePath = Join-Path $root 'target\release\xiaozhitiao.exe'
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Find-Iscc {
    $candidates = @()
    if ($env:ISCC) { $candidates += $env:ISCC }
    $candidates += @(
        (Join-Path $root 'tools\innosetup\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 7\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
    )
    foreach ($base in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
        if ($base) {
            $candidates += (Join-Path $base 'Inno Setup 7\ISCC.exe')
            $candidates += (Join-Path $base 'Inno Setup 6\ISCC.exe')
        }
    }
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c -PathType Leaf)) { return $c }
    }
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return $null
}

function Find-Cargo {
    $cmd = Get-Command cargo.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $fallback = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (Test-Path -LiteralPath $fallback) { return $fallback }
    throw '找不到 cargo，请先安装 Rust 工具链并把它加入 PATH。'
}

# 1. 解析并更新版本号
$toml = [IO.File]::ReadAllText($cargoToml, [Text.Encoding]::UTF8)
$match = [regex]::Match($toml, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $match.Success) { throw '在 Cargo.toml 中找不到 package.version。' }
$current = $match.Groups[1].Value
if ([string]::IsNullOrWhiteSpace($Version)) { $Version = $current }
$Version = $Version.Trim()
if ($Version.StartsWith('v') -or $Version.StartsWith('V')) { $Version = $Version.Substring(1) }
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "版本号格式不正确：$Version（请使用 x.y.z 形式，例如 1.2.3）"
}
if ($Version -ne $current) {
    $toml = [regex]::Replace($toml, '(?m)^version\s*=\s*"[^"]+"', "version = `"$Version`"", 1)
    [IO.File]::WriteAllText($cargoToml, $toml, $utf8NoBom)
    Write-Host "版本号：$current -> $Version（已写入 Cargo.toml）"
} else {
    Write-Host "版本号：$Version"
}

# 2. 编译 release 可执行文件
if (-not $SkipBuild) {
    $cargo = Find-Cargo
    Push-Location $root
    try {
        Write-Host '正在编译 release（cargo build --release）...'
        & $cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release 失败（退出码 $LASTEXITCODE）" }
    } finally {
        Pop-Location
    }
}
if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
    throw "找不到编译产物：$exePath（可去掉 -SkipBuild 重新打包）"
}

# 3. 用 Inno Setup 生成安装程序
$iscc = Find-Iscc
if (-not $iscc) {
    throw '找不到 Inno Setup（ISCC.exe）。请先安装：https://jrsoftware.org/isdl.php （或 winget install JRSoftware.InnoSetup），安装后重新运行本脚本。'
}
Write-Host "正在生成安装程序（$iscc）..."
& $iscc "/DAppVersion=$Version" $issPath
if ($LASTEXITCODE -ne 0) { throw "Inno Setup 编译失败（退出码 $LASTEXITCODE）" }

$setup = Join-Path $root "dist\LittleNotes-Setup-$Version.exe"
if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) {
    throw "未生成预期的安装程序：$setup"
}
$size = (Get-Item -LiteralPath $setup).Length
$hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
Write-Host ''
Write-Host "打包完成：$setup"
Write-Host ("文件大小：{0:N2} MB" -f ($size / 1MB))
Write-Host "SHA256：$hash"
