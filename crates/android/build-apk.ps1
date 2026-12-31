#requires -Version 7.0
<#
.SYNOPSIS
藏器 Android APK 打包脚本（不依赖 Gradle / cargo-apk）。

步骤：cargo 交叉编译 .so → javac/d8 编译 MainActivity → aapt2 编译资源与清单 → 组装 APK → zipalign → apksigner 签名。

.PARAMETER Release
打 release 版（默认 debug）。release 需要签名：参数 -Keystore/-KeystorePassword，
或环境变量 CARGO_APK_RELEASE_KEYSTORE / CARGO_APK_RELEASE_KEYSTORE_PASSWORD。

.PARAMETER Abis
要打包的 ABI，默认 arm64-v8a 与 x86_64（模拟器）。

.OUTPUTS
每个 ABI 单独打一个包（Armory-android-<abi>.apk），再把所有 ABI 合打一个通用包（Armory-android.apk），
输出到 target\<debug|release>\apk\。
#>
param(
    [switch]$Release,
    [string]$Keystore = $env:CARGO_APK_RELEASE_KEYSTORE,
    [string]$KeystorePassword = $env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD,
    [string[]]$Abis = @("arm64-v8a", "x86_64")
)

$ErrorActionPreference = "Stop"
$crate = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = (Resolve-Path (Join-Path $crate "..\..")).Path
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = (Get-Command cargo).Source }

# ---- 版本号（取根 Cargo.toml 的 workspace.package.version） ----
$rootToml = Get-Content (Join-Path $root "Cargo.toml") -Raw
if ($rootToml -notmatch '(?ms)\[workspace\.package\].*?^\s*version\s*=\s*"([^"]+)"') { throw "cannot read workspace version" }
$version = $Matches[1]
$parts = $version.Split(".")
$versionCode = [int]$parts[0] * 1000000 + [int]$parts[1] * 1000 + [int]$parts[2]

# minSdk 28：兼容 Android 9（API 28）。
# 29+ 仍用 MediaStore.Downloads（分区存储）发布到系统公共「下载」目录；
# 28 及以下没有该 API，由 Java 侧 LegacyDownloads 写公共 Download/Armory + ArmoryFilesProvider 提供 content:// URI。
$minSdk = 28
$targetSdk = 33
$package = "com.luoronghui.armory"
$appName = "armory_android"

# ---- 工具链定位 ----
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { Join-Path $env:LOCALAPPDATA "Android\Sdk" }
$ndk = if ($env:ANDROID_NDK_HOME) { $env:ANDROID_NDK_HOME } else {
    (Get-ChildItem (Join-Path $sdk "ndk") -Directory | Sort-Object Name | Select-Object -Last 1).FullName
}
$buildTools = (Get-ChildItem (Join-Path $sdk "build-tools") -Directory | Sort-Object { [version]$_.Name } | Select-Object -Last 1).FullName
$platform = if (Test-Path (Join-Path $sdk "platforms\android-$targetSdk")) { "android-$targetSdk" } else {
    (Get-ChildItem (Join-Path $sdk "platforms") -Directory | Sort-Object { [version]($_.Name -replace '^android-','') } | Select-Object -Last 1).Name
}
$androidJar = Join-Path $sdk "platforms\$platform\android.jar"
$javaExe = (Get-Command java.exe).Source
$javaHome = Split-Path (Split-Path $javaExe)
$javac = Join-Path $javaHome "bin\javac.exe"

Write-Host "version=$version ($versionCode) sdk=$sdk"
Write-Host "ndk=$ndk"
Write-Host "buildTools=$buildTools platform=$platform"

$profile = if ($Release) { "release" } else { "debug" }
$outDir = Join-Path $root "target\$profile\apk"
New-Item -ItemType Directory -Force $outDir | Out-Null
$work = Join-Path $root "target\android-build\$profile"
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Force $work | Out-Null

# ---- 1. 交叉编译原生库 ----
$hostTag = "windows-x86_64"
$prebuilt = Join-Path $ndk "toolchains\llvm\prebuilt\$hostTag\bin"
$abiToTriple = @{ "arm64-v8a" = "aarch64-linux-android"; "x86_64" = "x86_64-linux-android" }

$libs = @{}
foreach ($abi in $Abis) {
    $triple = $abiToTriple[$abi]
    if (-not $triple) { throw "unsupported abi: $abi" }
    $clang = Join-Path $prebuilt "$triple$minSdk-clang.cmd"
    if (-not (Test-Path $clang)) { $clang = Join-Path $prebuilt "$triple$minSdk-clang.cmd" }
    $clangpp = Join-Path $prebuilt "$triple$minSdk-clang++.cmd"
    $ar = Join-Path $prebuilt "llvm-ar.exe"
    $upper = $triple.ToUpper().Replace("-", "_")

    $envArgs = @{
        "CC_$triple"          = $clang
        "CXX_$triple"         = $clangpp
        "AR_$triple"          = $ar
        "CARGO_TARGET_${upper}_LINKER" = $clang
        "CARGO_TARGET_${upper}_AR"     = $ar
        "ANDROID_NDK_HOME"    = $ndk
        "ANDROID_HOME"        = $sdk
    }
    $saved = @{}
    foreach ($k in $envArgs.Keys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $envArgs[$k]) }
    try {
        $cargoArgs = @("build", "-p", "armory-android", "--lib", "--target", $triple)
        if ($Release) { $cargoArgs += "--release" }
        Write-Host ">> cargo $($cargoArgs -join ' ')"
        & $cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed for $triple" }
    } finally {
        foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) }
    }
    $so = Join-Path $root "target\$triple\$profile\lib$appName.so"
    if (-not (Test-Path $so)) { throw "missing $so" }
    $libs[$abi] = $so
}

# ---- 2. 编译 MainActivity → dex ----
$classesDir = Join-Path $work "classes"
New-Item -ItemType Directory -Force $classesDir | Out-Null
$javaSrc = Join-Path $crate "java"
$javaFiles = @(Get-ChildItem $javaSrc -Recurse -Filter *.java | ForEach-Object { $_.FullName })
Write-Host ">> javac"
& $javac -encoding UTF-8 -source 8 -target 8 -bootclasspath $androidJar -d $classesDir @javaFiles 2>&1 |
    Where-Object { $_ -notmatch 'bootstrap class path|source value 8|target value 8|deprecat' } | ForEach-Object { Write-Host $_ }
if ($LASTEXITCODE -ne 0) { throw "javac failed" }

$dexDir = Join-Path $work "dex"
New-Item -ItemType Directory -Force $dexDir | Out-Null
Write-Host ">> jar + d8"
# 先打包 classes.jar 再交给 d8，避免 Java 类/内部类较多时触发 Windows 命令行长度上限
$jarExe = Join-Path $javaHome "bin\jar.exe"
$classesJar = Join-Path $work "classes.jar"
& $jarExe cf $classesJar -C $classesDir .
if ($LASTEXITCODE -ne 0) { throw "jar failed" }
& (Join-Path $buildTools "d8.bat") --lib $androidJar --min-api $minSdk --output $dexDir $classesJar
if ($LASTEXITCODE -ne 0) { throw "d8 failed" }
$dex = Join-Path $dexDir "classes.dex"

# ---- 3. aapt2 编译资源 + 清单 ----
$resZip = Join-Path $work "res.zip"
$baseApk = Join-Path $work "base.apk"
Write-Host ">> aapt2 compile/link"
& (Join-Path $buildTools "aapt2.exe") compile --dir (Join-Path $crate "res") -o $resZip
if ($LASTEXITCODE -ne 0) { throw "aapt2 compile failed" }
& (Join-Path $buildTools "aapt2.exe") link -o $baseApk -I $androidJar --manifest (Join-Path $crate "AndroidManifest.xml") -R $resZip `
    --auto-add-overlay --min-sdk-version $minSdk --target-sdk-version $targetSdk `
    --version-code $versionCode --version-name $version --java (Join-Path $work "gen")
if ($LASTEXITCODE -ne 0) { throw "aapt2 link failed" }

# ---- 4-5. 按 ABI 分组组装 APK（单个 ABI 包 + 通用包）→ zipalign → 签名 ----
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

if ($Release) {
    if (-not $Keystore -or -not $KeystorePassword) {
        throw "release 需要签名：传 -Keystore/-KeystorePassword，或设置环境变量 CARGO_APK_RELEASE_KEYSTORE / CARGO_APK_RELEASE_KEYSTORE_PASSWORD"
    }
} else {
    $Keystore = Join-Path $env:USERPROFILE ".android\debug.keystore"
    $KeystorePassword = "android"
}

function Build-Apk([string[]]$abis, [string]$fileName) {
    $tag = $fileName -replace '\.apk$', ''
    $unsigned = Join-Path $work "$tag-unsigned.apk"
    $aligned = Join-Path $work "$tag-aligned.apk"
    $outApk = Join-Path $outDir $fileName

    Copy-Item $baseApk $unsigned -Force
    $zip = [System.IO.Compression.ZipFile]::Open($unsigned, [System.IO.Compression.ZipArchiveMode]::Update)
    try {
        $dexEntry = $zip.CreateEntry("classes.dex", [System.IO.Compression.CompressionLevel]::Optimal)
        $es = $dexEntry.Open(); $fs = [System.IO.File]::OpenRead($dex); $fs.CopyTo($es); $fs.Close(); $es.Close()
        foreach ($abi in $abis) {
            $entryName = "lib/$abi/lib$appName.so"
            $entry = $zip.CreateEntry($entryName, [System.IO.Compression.CompressionLevel]::Optimal)
            $es = $entry.Open(); $fs = [System.IO.File]::OpenRead($libs[$abi]); $fs.CopyTo($es); $fs.Close(); $es.Close()
        }
    } finally { $zip.Dispose() }

    Write-Host ">> zipalign ($fileName)"
    & (Join-Path $buildTools "zipalign.exe") -f -p 4 $unsigned $aligned
    if ($LASTEXITCODE -ne 0) { throw "zipalign failed" }

    Write-Host ">> apksigner ($fileName)"
    # 显式打开 v1/v2/v3：兼容老设备（Android 9），也避免新版 build-tools 默认只出 v3 导致的安装兼容问题
    & (Join-Path $buildTools "apksigner.bat") sign --ks $Keystore --ks-pass "pass:$KeystorePassword" `
        --v1-signing-enabled true --v2-signing-enabled true --v3-signing-enabled true `
        --out $outApk $aligned
    if ($LASTEXITCODE -ne 0) { throw "apksigner failed" }

    $size = [math]::Round((Get-Item $outApk).Length / 1MB, 2)
    Write-Host "APK: $outApk ($size MB) [$($abis -join '+')]"
}

# 分开打：每个 ABI 一个独立包；合起来打：所有 ABI 装进通用包
foreach ($abi in $Abis) {
    Build-Apk @($abi) "Armory-android-$abi.apk"
}
Build-Apk $Abis "Armory-android.apk"