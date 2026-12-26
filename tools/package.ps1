#Requires -Version 7.0
<#
.SYNOPSIS
  一键打包「藏器 · Armory」：同步/校验版本号 → cargo build --release → WiX MSI → Inno Setup 安装向导。

.DESCRIPTION
  产物（dist\ 下，不发布便携版）：
    · dist\Armory-<版本>-x64.msi      WiX v5 安装包（按机器安装，需管理员）
    · dist\Armory-Setup-<版本>.exe    Inno Setup 6 安装向导（按用户安装，免管理员）

  版本号以 Cargo.toml 为准，需要同步的 5 处：
    Cargo.toml / build.rs / src\ui.rs（VERSION）/ installer.iss / installer.wxs
  · 不传 -Version：只校验这 5 处是否一致，不一致直接报错并列出差异；
  · 传 -Version：先把这 5 处全部同步成目标版本号，再校验、编译、打包。

.PARAMETER Version
  可选。目标版本号（如 1.18.12）。不传则使用 Cargo.toml 当前版本。
.PARAMETER SkipBuild
  跳过 cargo build --release，直接用现有 target\release\software-hub.exe 重新打包。
.PARAMETER SkipMsi
  跳过 WiX MSI。
.PARAMETER SkipSetup
  跳过 Inno Setup 安装向导。

.EXAMPLE
  pwsh -File tools\package.ps1
  pwsh -File tools\package.ps1 -Version 1.18.12
  pwsh -File tools\package.ps1 -SkipBuild

.LINK
  tools\release.ps1（打包 + 提交 + 打标签 + 推送 + 上传 Gitee Release）
#>
[CmdletBinding()]
param(
    [string]$Version,
    [switch]$SkipBuild,
    [switch]$SkipMsi,
    [switch]$SkipSetup
)

$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }

$Root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $Root
$Utf8NoBom = [Text.UTF8Encoding]::new($false)
$T0 = Get-Date

function Step([string]$msg) { Write-Host ""; Write-Host "==> $msg" -ForegroundColor Cyan }
function Info([string]$msg) { Write-Host "    $msg" }
function Warn([string]$msg) { Write-Host "    ! $msg" -ForegroundColor Yellow }
function Fail([string]$msg) { throw $msg }

function Read-Text([string]$rel) {
    $p = Join-Path $Root $rel
    if (-not (Test-Path -LiteralPath $p)) { Fail "找不到文件：$rel" }
    return [IO.File]::ReadAllText($p, [Text.Encoding]::UTF8)
}

function Write-Text([string]$rel, [string]$text) {
    [IO.File]::WriteAllText((Join-Path $Root $rel), $text, $Utf8NoBom)
}

function Get-TextMatch([string]$text, [string]$pattern, [string]$what) {
    $m = [regex]::Match($text, $pattern)
    if (-not $m.Success) { Fail "无法解析 $what（对应文件格式可能被改过）" }
    return $m.Groups[1].Value
}

function Replace-Once([string]$text, [string]$pattern, [string]$replacement, [string]$what) {
    $rx = [regex]::new($pattern)
    $n = $rx.Matches($text).Count
    if ($n -ne 1) { Fail "同步版本号失败：$what 匹配到 $n 处（应为 1 处）" }
    return $rx.Replace($text, $replacement, 1)
}

function Get-CargoVersion {
    return Get-TextMatch (Read-Text 'Cargo.toml') '(?ms)^\[package\][^\[]*?^version\s*=\s*"([^"]+)"' 'Cargo.toml [package].version'
}

function Get-VersionState {
    $st = [ordered]@{}
    $st['Cargo.toml']                      = Get-CargoVersion
    $st['build.rs ProductVersion']         = Get-TextMatch (Read-Text 'build.rs') 'ProductVersion",\s*"([^"]+)"' 'build.rs ProductVersion'
    $st['build.rs FileVersion']            = Get-TextMatch (Read-Text 'build.rs') 'FileVersion",\s*"([^"]+)"' 'build.rs FileVersion'
    $st['src\ui.rs VERSION']               = Get-TextMatch (Read-Text 'src\ui.rs') 'pub const VERSION: &str = "([^"]+)"' 'src\ui.rs VERSION'
    $st['installer.iss MyAppVersion']      = Get-TextMatch (Read-Text 'installer.iss') '#define MyAppVersion "([^"]+)"' 'installer.iss MyAppVersion'
    $st['installer.iss VersionInfoVersion'] = Get-TextMatch (Read-Text 'installer.iss') 'VersionInfoVersion=([0-9.]+)' 'installer.iss VersionInfoVersion'
    $st['installer.wxs Version']           = Get-TextMatch (Read-Text 'installer.wxs') '(?s)<Package\b[^>]*?\bVersion="([^"]+)"' 'installer.wxs Package Version'
    return $st
}

function Test-VersionState([string]$ver) {
    $st = Get-VersionState
    $diffs = @()
    foreach ($k in $st.Keys) {
        $want = if ($k -in @('build.rs FileVersion', 'installer.iss VersionInfoVersion')) { "$ver.0" } else { $ver }
        if ($st[$k] -ne $want) { $diffs += "  $k = $($st[$k])  （应为 $want）" }
    }
    return $diffs
}

function Sync-Version([string]$ver) {
    if ($ver -notmatch '^\d+\.\d+\.\d+$') { Fail "版本号格式不对：$ver（应形如 1.18.12）" }
    $changed = @()

    $p = 'Cargo.toml'; $t = Read-Text $p
    $n = Replace-Once $t '(?ms)^(\[package\][^\[]*?^version\s*=\s*")[^"]+(")' ('${1}' + $ver + '${2}') "$p [package].version"
    if ($n -ne $t) { Write-Text $p $n; $changed += $p }

    $p = 'build.rs'; $t = Read-Text $p
    $n = Replace-Once $t '(ProductVersion",\s*")[^"]+(")' ('${1}' + $ver + '${2}') "$p ProductVersion"
    $n = Replace-Once $n '(FileVersion",\s*")[^"]+(")' ('${1}' + $ver + '.0${2}') "$p FileVersion"
    if ($n -ne $t) { Write-Text $p $n; $changed += $p }

    $p = 'src\ui.rs'; $t = Read-Text $p
    $n = Replace-Once $t '(pub const VERSION: &str = ")[^"]+(")' ('${1}' + $ver + '${2}') "$p VERSION"
    if ($n -ne $t) { Write-Text $p $n; $changed += $p }

    $p = 'installer.iss'; $t = Read-Text $p
    $n = Replace-Once $t '(#define MyAppVersion ")[^"]+(")' ('${1}' + $ver + '${2}') "$p MyAppVersion"
    $n = Replace-Once $n '(VersionInfoVersion=)[0-9.]+' ('${1}' + $ver + '.0') "$p VersionInfoVersion"
    if ($n -ne $t) { Write-Text $p $n; $changed += $p }

    $p = 'installer.wxs'; $t = Read-Text $p
    $n = Replace-Once $t '(?s)(<Package\b[^>]*?\bVersion=")[^"]+(")' ('${1}' + $ver + '${2}') "$p Package Version"
    $n = Replace-Once $n '(Armory-)[0-9]+\.[0-9]+\.[0-9]+(-x64\.msi)' ('${1}' + $ver + '${2}') "$p 注释中的输出文件名"
    if ($n -ne $t) { Write-Text $p $n; $changed += $p }

    if ($changed.Count -eq 0) {
        Info "5 处版本号已经是 $ver，无需改动"
    } else {
        foreach ($f in $changed) { Info "已更新 $f" }
    }
}

function Remove-Stale([string]$full, [string]$rel) {
    if (-not (Test-Path -LiteralPath $full)) { return }
    try { Remove-Item -LiteralPath $full -Force -ErrorAction Stop }
    catch { Fail "$rel 正被其他进程占用，无法覆盖（可能安装向导/卸载窗口尚未关闭，或文件被预览占用）。请关闭后重试。" }
}

function Find-Cargo {
    $c = Get-Command cargo -ErrorAction SilentlyContinue
    if ($c) { return $c.Source }
    $p = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (Test-Path -LiteralPath $p) { return $p }
    Fail '找不到 cargo：请安装 Rust（rustup）或把 %USERPROFILE%\.cargo\bin 加入 PATH'
}

function Find-Wix {
    $c = Get-Command wix -ErrorAction SilentlyContinue
    if ($c) { return $c.Source }
    $p = Join-Path $env:USERPROFILE '.dotnet\tools\wix.exe'
    if (Test-Path -LiteralPath $p) { return $p }
    Fail '找不到 wix：请先执行 dotnet tool install --global wix（需 .NET SDK 8+）'
}

function Find-Iscc {
    $c = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($c) { return $c.Source }
    $cands = @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
        'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
        'C:\Program Files\Inno Setup 6\ISCC.exe'
    )
    foreach ($p in $cands) { if (Test-Path -LiteralPath $p) { return $p } }
    Fail '找不到 Inno Setup 6 的 ISCC.exe：请安装 Inno Setup 6'
}

# ---------------------------------------------------------------- 1. 版本号
Step '1/4 版本号'
if ($Version) {
    $Version = $Version.Trim().TrimStart('v', 'V')
    Step "同步 5 处版本号 → $Version"
    Sync-Version $Version
}
$ver = Get-CargoVersion
Info "目标版本：$ver"

$diffs = @(Test-VersionState $ver)
if ($diffs.Count -gt 0) {
    Fail ("5 处版本号不一致：`n" + ($diffs -join "`n") + "`n请运行 pwsh -File tools\package.ps1 -Version $ver 自动同步")
}
Info '校验通过：Cargo.toml / build.rs / src\ui.rs / installer.iss / installer.wxs'

# ---------------------------------------------------------------- 2. 编译
$exe = Join-Path $Root 'target\release\software-hub.exe'
if (-not $SkipBuild) {
    Step '2/4 cargo build --release'
    $cargo = Find-Cargo
    Info "cargo: $cargo"
    & $cargo build --release
    if ($LASTEXITCODE -ne 0) { Fail "cargo build --release 失败（exit $LASTEXITCODE）" }
} else {
    Step '2/4 跳过编译（-SkipBuild）'
    if (-not (Test-Path -LiteralPath $exe)) { Fail "找不到已编译的 $exe，不能用 -SkipBuild；请去掉该参数重新编译" }
}
if (-not (Test-Path -LiteralPath $exe)) { Fail "未找到编译产物：$exe" }
$exeInfo = Get-Item -LiteralPath $exe
$exeVer = $exeInfo.VersionInfo.FileVersion
Info ("软件本体：target\release\software-hub.exe（FileVersion {0}，{1:N2} MB）" -f $exeVer, ($exeInfo.Length / 1MB))
if ($exeVer -and $exeVer -notlike "$ver.*") {
    Warn "exe 的 FileVersion（$exeVer）与目标版本 $ver 不一致：exe 可能是旧版本编译的，建议不要加 -SkipBuild"
}

$dist = Join-Path $Root 'dist'
if (-not (Test-Path -LiteralPath $dist)) { New-Item -ItemType Directory -Path $dist | Out-Null }

# ---------------------------------------------------------------- 3. MSI / Setup
$products = @()
$msiRel = "dist\Armory-$ver-x64.msi"
$setupRel = "dist\Armory-Setup-$ver.exe"

if (-not $SkipMsi) {
    Step "3/4 WiX MSI → $msiRel"
    $wix = Find-Wix
    Info "wix: $wix"
    $msiFull = Join-Path $Root $msiRel
    if (Test-Path -LiteralPath $msiFull) { Remove-Stale $msiFull $msiRel }
    & $wix build installer.wxs -arch x64 -culture zh-CN -ext WixToolset.UI.wixext -o $msiRel
    if ($LASTEXITCODE -ne 0) { Fail "WiX 构建 MSI 失败（exit $LASTEXITCODE）" }
    if (-not (Test-Path -LiteralPath $msiFull)) { Fail "WiX 返回成功但没有生成 $msiRel" }
    $products += Get-Item -LiteralPath $msiFull
} else {
    Step '3/4 跳过 WiX MSI（-SkipMsi）'
    if (Test-Path -LiteralPath (Join-Path $Root $msiRel)) { $products += Get-Item -LiteralPath (Join-Path $Root $msiRel) }
}

if (-not $SkipSetup) {
    Step "4/4 Inno Setup 安装向导 → $setupRel"
    $iscc = Find-Iscc
    Info "ISCC: $iscc"
    $setupFull = Join-Path $Root $setupRel
    if (Test-Path -LiteralPath $setupFull) { Remove-Stale $setupFull $setupRel }
    & $iscc installer.iss
    if ($LASTEXITCODE -ne 0) { Fail "Inno Setup 构建 Setup 失败（exit $LASTEXITCODE）" }
    if (-not (Test-Path -LiteralPath $setupFull)) { Fail "ISCC 返回成功但没有生成 $setupRel" }
    $products += Get-Item -LiteralPath $setupFull
} else {
    Step '4/4 跳过 Inno Setup（-SkipSetup）'
    if (Test-Path -LiteralPath (Join-Path $Root $setupRel)) { $products += Get-Item -LiteralPath (Join-Path $Root $setupRel) }
}

if ($products.Count -eq 0) {
    if ($SkipMsi -and $SkipSetup) {
        Step "版本号校验完成 · v$ver（-SkipMsi -SkipSetup：未打包）"
        exit 0
    }
    Fail '没有任何产物（是否同时传了 -SkipMsi 和 -SkipSetup？）'
}

# ---------------------------------------------------------------- 汇总
Step "打包完成 · v$ver"
foreach ($f in $products) {
    $sha = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLower()
    Info ("{0}  |  {1:N2} MB  |  {2}" -f $f.Name, ($f.Length / 1MB), $f.FullName)
    Info ("    SHA256 {0}" -f $sha)
}
Info ("耗时 {0:N1} 秒" -f ((Get-Date) - $T0).TotalSeconds)
Write-Host ""
Write-Host "下一步：pwsh -File tools\release.ps1 -SkipPackage   # 提交 + 打标签 + 推送 + 上传 Gitee Release" -ForegroundColor DarkGray