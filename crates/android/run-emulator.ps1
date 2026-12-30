#requires -Version 7.0
<#
.SYNOPSIS
一键打开藏器 Android 端：启动模拟器 → 等待开机 → 安装 APK → 打开「藏器」。

.DESCRIPTION
模拟器已在运行时会直接复用，不重复启动；已安装的 APK 通过 adb install -r -d 覆盖升级。
需要重新打包时加 -Build（调用 crates/android/build-apk.ps1）。

.PARAMETER Avd
模拟器 AVD 名称，默认 Medium_Phone_API_36.1。

.PARAMETER Apk
要安装的 APK 路径，默认 target\debug\apk\Armory-android.apk（-Release 时为 target\release\apk\Armory-android.apk）。

.PARAMETER Release
使用 Release 版产物。

.PARAMETER Build
运行前先调用 build-apk.ps1 重新构建。

.PARAMETER SkipInstall
跳过安装，只拉起已安装的 App。

.PARAMETER TimeoutSec
等待模拟器开机完成的超时秒数，默认 240。

.EXAMPLE
pwsh crates/android/run-emulator.ps1
.EXAMPLE
pwsh crates/android/run-emulator.ps1 -Build
.EXAMPLE
pwsh crates/android/run-emulator.ps1 -SkipInstall
#>
param(
    [string]$Avd = "Medium_Phone_API_36.1",
    [string]$Apk,
    [switch]$Release,
    [switch]$Build,
    [switch]$SkipInstall,
    [int]$TimeoutSec = 240
)

$ErrorActionPreference = "Stop"

$crate = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = (Resolve-Path (Join-Path $crate "..\..")).Path
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { Join-Path $env:LOCALAPPDATA "Android\Sdk" }
$adb = Join-Path $sdk "platform-tools\adb.exe"
$emulator = Join-Path $sdk "emulator\emulator.exe"

$package = "com.luoronghui.armory"
$activity = "$package/$package.MainActivity"

if (-not (Test-Path $adb)) { throw "找不到 adb：$adb（请确认 Android SDK platform-tools 已安装）" }
if (-not (Test-Path $emulator)) { throw "找不到模拟器：$emulator（请确认 SDK 的 emulator 组件已安装）" }

$profile = if ($Release) { "release" } else { "debug" }
if (-not $Apk) { $Apk = Join-Path $root "target\$profile\apk\Armory-android.apk" }

function Get-EmulatorSerial {
    $lines = & $adb devices 2>$null
    foreach ($line in $lines) {
        if ($line -match '^(emulator-\d+)\s+device\b') { return $Matches[1] }
    }
    return $null
}

# ---- 1. 启动模拟器（已在运行则复用） ----
$serial = Get-EmulatorSerial
if ($serial) {
    Write-Host "模拟器已在运行：$serial"
} else {
    $avds = @(& $emulator -list-avds 2>$null)
    if ($avds -notcontains $Avd) {
        throw "找不到 AVD「$Avd」。当前可用：$($avds -join '、')"
    }
    Write-Host "启动模拟器 $Avd ..."
    Start-Process -FilePath $emulator -ArgumentList @("-avd", $Avd, "-no-snapshot-load", "-no-boot-anim") | Out-Null

    # ---- 2. 等待开机完成 ----
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $booted = $false
    while ((Get-Date) -lt $deadline) {
        $serial = Get-EmulatorSerial
        if ($serial) {
            $boot = (& $adb -s $serial shell getprop sys.boot_completed 2>$null | Out-String).Trim()
            if ($boot -eq "1") { $booted = $true; break }
        }
        Start-Sleep -Seconds 2
    }
    if (-not $booted) {
        throw "等待模拟器开机超时（${TimeoutSec} 秒）。可查看模拟器窗口状态，或加 -TimeoutSec 增大等待时间。"
    }
    Write-Host "模拟器已开机：$serial"
}

# ---- 3. 构建（可选） ----
if ($Build) {
    $buildArgs = @((Join-Path $crate "build-apk.ps1"))
    if ($Release) { $buildArgs += "-Release" }
    & pwsh -NoProfile -File @buildArgs
    if ($LASTEXITCODE -ne 0) { throw "构建失败" }
}

# ---- 4. 安装 APK ----
if (-not $SkipInstall) {
    if (-not (Test-Path -LiteralPath $Apk)) {
        throw "找不到 APK：$Apk。请先执行 pwsh crates/android/build-apk.ps1，或加 -Build 参数自动构建。"
    }
    Write-Host "安装 $Apk ..."
    $out = (& $adb -s $serial install -r -d $Apk 2>&1 | Out-String)
    Write-Host $out.Trim()
    if ($LASTEXITCODE -ne 0 -or $out -notmatch 'Success') {
        throw "APK 安装失败。若为签名不一致，请先执行：& `"$adb`" -s $serial uninstall $package 后重试。"
    }
}

# ---- 5. 打开「藏器」 ----
Write-Host "打开藏器 ..."
$start = (& $adb -s $serial shell am start -n $activity 2>&1 | Out-String)
Write-Host $start.Trim()
if ($LASTEXITCODE -ne 0 -or $start -match '^(Error|Exception)') {
    throw "启动 App 失败。确认已安装：& `"$adb`" -s $serial shell pm list packages $package"
}

Write-Host "完成：藏器已在 $serial 上打开。"
