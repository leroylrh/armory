#Requires -Version 7.0
<#
.SYNOPSIS
  一键发布「藏器 · Armory」：打包 → git 提交 → 打标签 v<版本> → 推送（Gitee + GitHub）→ 上传 Gitee / GitHub Release。

.DESCRIPTION
  串联 tools\package.ps1 与 tools\publish_release.py，默认完整流程：
    1. 打包（调用 package.ps1：同步/校验版本号 → cargo build --release → WiX MSI → Inno Setup）
    2. git add -A && git commit -m "release: v<版本>"
    3. 打标签 v<版本>（已存在且指向当前 HEAD、工作区干净则复用；已存在但 HEAD 已前进或还有
       未提交改动则提前拒绝，避免同一版本号发布出不一致的产物）
    4. git push origin / github <分支> 与标签（存在哪个远端推哪个）
    5. 调用 tools\publish_release.py --github 创建/更新 Gitee 与 GitHub Release 并上传 MSI + Setup + Android 三个 APK
       （CHANGELOG.md「更新记录」里对应中位版本分组下的「### v<版本>」小节会作为更新说明；不发布便携版）

  令牌来源优先级：
    -Token 参数 → 环境变量 GITEE_TOKEN → 应用「设置 → 项目仓库与更新」里保存的 Gitee 令牌
    → 运行时交互输入（gitee.com → 设置 → 安全设置 → 私人令牌，勾选 projects）。
    GitHub 令牌：-GitHubToken → 环境变量 GITHUB_TOKEN → 应用设置里的 GitHub 令牌。
    缺令牌时会在改动 git 之前就提示，避免推完才发现传不上去。

.PARAMETER Version
  可选。先把版本号同步为目标值再打包发布（如 1.18.12）；不传则用 Cargo.toml 当前版本。
.PARAMETER Message
  提交说明，默认 "release: v<版本>"。
.PARAMETER Token
  Gitee 私人令牌。
.PARAMETER GitHubToken
  GitHub 令牌（默认读 GITHUB_TOKEN / GH_TOKEN 或应用设置里的 github_token）。
.PARAMETER Branch
  要推送的分支，默认当前分支（通常是 main）。
.PARAMETER SkipPackage
  跳过打包，直接用 dist 下现有安装包（打包已完成、只补提交/发布时用）。
.PARAMETER SkipGit
  跳过提交、打标签和推送（只打包 + 上传 Release）。
.PARAMETER SkipPublish
  跳过 Gitee Release 上传（只打包 + 提交 + 打标签 + 推送）。
.PARAMETER DryRun
  演练：只打包或检查现有产物 + 打印将执行的 git 步骤 + publish_release.py --dry-run，
  不提交、不推送、不上传。
.PARAMETER Yes
  跳过交互确认（适合脚本/自动化调用）。

.EXAMPLE
  pwsh -File tools\release.ps1
  pwsh -File tools\release.ps1 -Version 1.18.12
  pwsh -File tools\release.ps1 -SkipPackage      # dist 已打好包，只提交 + 打标签 + 推送 + 上传
  pwsh -File tools\release.ps1 -SkipPackage -SkipGit   # 只补上传 Gitee Release
  pwsh -File tools\release.ps1 -DryRun           # 预览，无副作用

.LINK
  tools\package.ps1
  tools\publish_release.py
#>
[CmdletBinding()]
param(
    [string]$Version,
    [string]$Message,
    [string]$Token,
    [string]$GitHubToken,
    [string]$Branch,
    [switch]$SkipPackage,
    [switch]$SkipGit,
    [switch]$SkipPublish,
    [switch]$DryRun,
    [switch]$Yes
)

$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }

$Root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $Root
$T0 = Get-Date

function Step([string]$msg) { Write-Host ""; Write-Host "==> $msg" -ForegroundColor Cyan }
function Info([string]$msg) { Write-Host "    $msg" }
function Warn([string]$msg) { Write-Host "    ! $msg" -ForegroundColor Yellow }
function Fail([string]$msg) { throw $msg }

function Find-Python {
    if ($env:PYTHON -and (Test-Path -LiteralPath $env:PYTHON)) { return $env:PYTHON }
    foreach ($name in 'python', 'python3') {
        $c = Get-Command $name -ErrorAction SilentlyContinue
        if ($c -and $c.Source -and $c.Source -notmatch 'WindowsApps') { return $c.Source }
    }
    $cands = @(
        'D:\python\Python312\python.exe',
        (Join-Path $env:LOCALAPPDATA 'Programs\Python\Python312\python.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Python\Python313\python.exe'),
        'C:\Python312\python.exe'
    )
    foreach ($p in $cands) { if (Test-Path -LiteralPath $p) { return $p } }
    Fail '找不到 Python 3（tools\publish_release.py 需要）；可用环境变量 PYTHON 指定 python.exe 路径'
}

function Get-StoredGiteeToken {
    try {
        $p = Join-Path $env:APPDATA 'SoftwareHub\settings.json'
        if (-not (Test-Path -LiteralPath $p)) { return '' }
        $j = [IO.File]::ReadAllText($p, [Text.Encoding]::UTF8) | ConvertFrom-Json
        $t = [string]$j.gitee_token
        if ($t) { return $t.Trim() }
    } catch { }
    return ''
}

function Get-StoredGitHubToken {
    try {
        $p = Join-Path $env:APPDATA 'SoftwareHub\settings.json'
        if (-not (Test-Path -LiteralPath $p)) { return '' }
        $j = [IO.File]::ReadAllText($p, [Text.Encoding]::UTF8) | ConvertFrom-Json
        $t = [string]$j.github_token
        if ($t) { return $t.Trim() }
    } catch { }
    return ''
}

function Read-TokenInteractively {
    try {
        if (-not [Environment]::UserInteractive -or [Console]::IsInputRedirected) { return '' }
    } catch { return '' }
    $sec = Read-Host -AsSecureString '请输入 Gitee 私人令牌（gitee.com → 设置 → 安全设置 → 私人令牌，勾选 projects）'
    $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)
    try { return ([Runtime.InteropServices.Marshal]::PtrToStringAuto($bstr)).Trim() }
    finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
}

# ---------------------------------------------------------------- 1. 打包
Step '1/5 打包'
if (-not $SkipPackage) {
    $pkgArgs = @{}
    if ($Version) { $pkgArgs['Version'] = $Version }
    & (Join-Path $PSScriptRoot 'package.ps1') @pkgArgs
} else {
    Info '跳过打包（-SkipPackage），使用 dist 下现有产物'
}

# 版本号以 Cargo.toml 为准（package.ps1 在同步/编译后会写入最终版本）
$cargoTxt = [IO.File]::ReadAllText((Join-Path $Root 'Cargo.toml'), [Text.Encoding]::UTF8)
$vm = [regex]::Match($cargoTxt, '(?ms)^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"')
if (-not $vm.Success) { Fail '无法从 Cargo.toml 解析版本号' }
$ver = $vm.Groups[1].Value
$tag = "v$ver"
if (-not $Message) { $Message = "release: $tag" }
Info "发布版本：$ver（标签 $tag）"

$msi = Join-Path $Root "dist\Armory-$ver-x64.msi"
$setup = Join-Path $Root "dist\Armory-Setup-$ver.exe"
$apks = @(
    "dist\Armory-$ver-android.apk",
    "dist\Armory-$ver-android-arm64-v8a.apk",
    "dist\Armory-$ver-android-x86_64.apk"
) | ForEach-Object { Join-Path $Root $_ }
foreach ($f in @($msi, $setup) + $apks) {
    if (-not (Test-Path -LiteralPath $f)) { Fail "缺少安装包：$f`n请先运行 pwsh -File tools\package.ps1 与 crates\android\build-apk.ps1 -Release 并复制到 dist" }
    Info ("{0}  {1:N2} MB" -f (Split-Path $f -Leaf), ((Get-Item -LiteralPath $f).Length / 1MB))
}

# 当前分支 / 工作区状态
$branchName = if ($Branch) { $Branch } else { (& git -C $Root branch --show-current).Trim() }
if (-not $branchName) { $branchName = 'main' }
$dirty = @(& git -C $Root -c core.quotepath=false status --porcelain)
$remoteUrl = (& git -C $Root remote get-url origin 2>$null)
if ($LASTEXITCODE -ne 0 -or -not $remoteUrl) { Warn '未找到 git remote origin，推送步骤可能失败' }

# 同一版本号不能二次发布：本地已有标签，但 HEAD 已前进或工作区还有未提交改动 → 提前拒绝（不动 git）
$tagStaleMsg = $null
if (-not $SkipGit) {
    $existingTags = @(& git -C $Root tag --list $tag)
    if ($existingTags.Count -gt 0 -and $existingTags[0]) {
        $tagCommit = (& git -C $Root rev-list -n 1 $tag).Trim()
        $headNow = (& git -C $Root rev-parse HEAD).Trim()
        if ($tagCommit -ne $headNow -or $dirty.Count -gt 0) {
            $tc = $tagCommit.Substring(0, [Math]::Min(7, $tagCommit.Length))
            $hc = $headNow.Substring(0, [Math]::Min(7, $headNow.Length))
            $tagStaleMsg = ("标签 {0} 已存在（指向 {1}），当前 HEAD 是 {2}、未提交改动 {3} 个：同一版本号不能再发布新内容。`n" -f $tag, $tc, $hc, $dirty.Count) +
                "请升级版本号再发布（如：pwsh -File tools\release.ps1 -Version 1.18.12）；`n" +
                "如确需重发该版本：先删除本地与远端同名标签（git tag -d $tag；git push origin :refs/tags/$tag），再运行本脚本。"
        }
    }
}
if ($tagStaleMsg -and -not $DryRun) { Fail ("本次尚未改动 git。`n" + $tagStaleMsg) }

# ---------------------------------------------------------------- 令牌（放在改动 git 之前）
$remotesToPush = @('origin')
$allRemotes = @(& git -C $Root remote)
if ($allRemotes -contains 'github') { $remotesToPush += 'github' }
$ghToken = ''
$py = $null
if (-not $SkipPublish) {
    $py = Find-Python
    if (-not $DryRun) {
        if (-not $Token) { $Token = $env:GITEE_TOKEN }
        if (-not $Token) { $Token = Get-StoredGiteeToken }
        if (-not $Token) { $Token = Read-TokenInteractively }
        if (-not $Token) {
            Fail "缺少 Gitee 令牌（本次尚未改动 git）：`n  · 传入 -Token，或设置环境变量 `$env:GITEE_TOKEN = '...'`n  · 或在应用「设置 → 项目仓库与更新」里填写 Gitee 令牌后重跑`n  （gitee.com → 设置 → 安全设置 → 私人令牌，勾选 projects）`n  如只想先提交推送：加 -SkipPublish"
        }
        Info 'Gitee 令牌：已就绪'
        if ($remotesToPush -contains 'github') {
            if (-not $GitHubToken) { $GitHubToken = $env:GITHUB_TOKEN }
            if (-not $GitHubToken) { $GitHubToken = Get-StoredGitHubToken }
            if (-not $GitHubToken) {
                Fail "缺少 GitHub 令牌（本次尚未改动 git）：`n  · 传入 -GitHubToken，或设置环境变量 `$env:GITHUB_TOKEN = '...'`n  · 或在应用设置里填写 GitHub 令牌后重跑"
            }
            $ghToken = $GitHubToken
            Info 'GitHub 令牌：已就绪'
        }
    }
}

# ---------------------------------------------------------------- 演练
if ($DryRun) {
    Step '演练（-DryRun）：不会提交、推送或上传'
    Info ("分支：{0}    远端：{1}" -f $branchName, $remoteUrl)
    if ($dirty.Count -gt 0) {
        Info "未提交改动：$($dirty.Count) 个文件"
        foreach ($l in ($dirty | Select-Object -First 15)) { Info "  $l" }
        if ($dirty.Count -gt 15) { Info "  … 另有 $($dirty.Count - 15) 个" }
    } else {
        Info '工作区干净，没有需要提交的改动'
    }
    if ($tagStaleMsg) { Warn $tagStaleMsg }
    if (-not $SkipGit) {
        Info ("将执行：git add -A && git commit -m `"{0}`"" -f $Message)
        Info ("将执行：git tag {0}（如不存在）" -f $tag)
        foreach ($rm in $remotesToPush) {
            Info ("将执行：git push {0} {1}；git push {0} {2}" -f $rm, $branchName, $tag)
        }
    } else {
        Info '跳过 git 提交/标签/推送（-SkipGit）'
    }
    if (-not $SkipPublish) {
        Info '将执行：tools\publish_release.py --dry-run --github'
        $env:PYTHONIOENCODING = 'utf-8'
        $env:PYTHONUTF8 = '1'
        & $py (Join-Path $PSScriptRoot 'publish_release.py') $ver --dry-run --github
        if ($LASTEXITCODE -ne 0) { Fail 'publish_release.py --dry-run 失败' }
    } else {
        Info '跳过 Release 上传（-SkipPublish）'
    }
    return
}

# ---------------------------------------------------------------- 确认
if (-not $Yes) {
    Write-Host ""
    Write-Host "即将执行：" -ForegroundColor Yellow
    Write-Host ("  仓库：{0}    分支：{1}    版本：v{2}" -f $remoteUrl, $branchName, $ver)
    if (-not $SkipGit) {
        Write-Host ("  · git add -A && git commit -m `"{0}`"（当前待提交 {1} 个文件）" -f $Message, $dirty.Count)
        Write-Host ("  · git tag {0}（已存在且指向当前 HEAD 则复用）" -f $tag)
        Write-Host ("  · git push origin {0} 与标签 {1}" -f $branchName, $tag)
    } else {
        Write-Host '  · 跳过 git 提交/标签/推送（-SkipGit）'
    }
    if (-not $SkipPublish) {
        Write-Host ("  · 上传 Gitee Release {0}：Armory-{0}-x64.msi + Armory-Setup-{0}.exe" -f $ver)
    } else {
        Write-Host '  · 跳过 Gitee Release 上传（-SkipPublish）'
    }
    $ans = Read-Host "确认继续？(y/N)"
    if ($ans -notmatch '^(y|yes|是)$') {
        Info '已取消，未改动 git，也未上传。'
        exit 0
    }
}

# ---------------------------------------------------------------- 2-4. git
if (-not $SkipGit) {
    Step '2/5 提交改动'
    if ($dirty.Count -gt 0) {
        Info "待提交文件：$($dirty.Count) 个"
        foreach ($l in ($dirty | Select-Object -First 12)) { Info "  $l" }
        if ($dirty.Count -gt 12) { Info "  … 另有 $($dirty.Count - 12) 个" }
        & git -C $Root add -A
        if ($LASTEXITCODE -ne 0) { Fail 'git add -A 失败' }
        & git -C $Root commit -m $Message
        if ($LASTEXITCODE -ne 0) { Fail 'git commit 失败' }
    } else {
        Info '工作区干净，没有需要提交的改动'
    }

    Step "3/5 打标签 $tag"
    $existing = @(& git -C $Root tag --list $tag)
    if ($existing.Count -eq 0 -or -not $existing[0]) {
        & git -C $Root tag -a $tag -m "藏器 $tag"
        if ($LASTEXITCODE -ne 0) { Fail "创建标签 $tag 失败" }
        Info "已创建标签 $tag"
    } else {
        $tagCommit = (& git -C $Root rev-list -n 1 $tag).Trim()
        $head = (& git -C $Root rev-parse HEAD).Trim()
        if ($tagCommit -ne $head) {
            $tagMsg = ("标签 {0} 已存在且指向旧提交（{1}），但当前 HEAD 是 {2}。" -f $tag, $tagCommit, $head) +
                "请升级版本号，或删除旧标签后重试。"
            Fail $tagMsg
        }
        Info "标签 $tag 已存在并指向当前 HEAD，复用"
    }

    Step "4/5 推送（$($remotesToPush -join ' + ')）：$branchName + $tag"
    foreach ($rm in $remotesToPush) {
        & git -C $Root push $rm $branchName
        if ($LASTEXITCODE -ne 0) { Fail "git push $rm $branchName 失败" }
        & git -C $Root push $rm $tag
        if ($LASTEXITCODE -ne 0) { Fail "git push $rm $tag 失败" }
        Info "已推送 $rm：分支 $branchName 与标签 $tag"
    }
} else {
    Step '2-4/5 跳过 git 提交/标签/推送（-SkipGit）'
}

# ---------------------------------------------------------------- 5. Gitee + GitHub Release
$releaseUrl = "https://gitee.com/luoronghui/soft-manager/releases/tag/$tag"
$githubUrl = "https://github.com/leroylrh/armory/releases/tag/$tag"
if (-not $SkipPublish) {
    Step "5/5 上传 Gitee + GitHub Release（$tag）"
    $env:GITEE_TOKEN = $Token
    if ($ghToken) { $env:GITHUB_TOKEN = $ghToken }
    $env:PYTHONIOENCODING = 'utf-8'
    $env:PYTHONUTF8 = '1'
    $pubArgs = @($ver)
    if ($remotesToPush -contains 'github') { $pubArgs += '--github' }
    & $py (Join-Path $PSScriptRoot 'publish_release.py') @pubArgs
    if ($LASTEXITCODE -ne 0) { Fail "publish_release.py 失败（exit $LASTEXITCODE）；可修复后运行 pwsh -File tools\release.ps1 -SkipPackage -SkipGit 只补上传" }
} else {
    Step '5/5 跳过 Release 上传（-SkipPublish）'
}

# ---------------------------------------------------------------- 汇总
Step "发布完成 · 藏器 v$ver"
Info ("安装包：dist\Armory-{0}-x64.msi、dist\Armory-Setup-{0}.exe" -f $ver)
if (-not $SkipPublish) {
    Info "Gitee Release：$releaseUrl"
    if ($remotesToPush -contains 'github') { Info "GitHub Release：$githubUrl" }
}
Info ("耗时 {0:N1} 秒" -f ((Get-Date) - $T0).TotalSeconds)