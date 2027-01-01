#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""发布 Gitee Release 并上传 dist 里的安装包资产。

背景：`git push --tags` 只会推标签（Tag），不会生成 Gitee「发行版（Release）」，
所以需要本脚本（或网页「新建发行版」）来创建 Release 并上传附件。

用法（PowerShell）：
    D:\\python\\Python312\\python.exe tools\\publish_release.py            # 版本号取自 Cargo.toml
    D:\\python\\Python312\\python.exe tools\\publish_release.py --token xxx 1.2.0
    D:\\python\\Python312\\python.exe tools\\publish_release.py --notes-since 1.18.9 1.18.13

令牌读取顺序：--token → 环境变量 GITEE_TOKEN → 项目根目录 `.gitee_token` / `.gitee_key`
（这两个文件已写入 .gitignore，仅保存在本机，跨对话直接可用，不会提交到仓库）。

令牌：gitee.com → 右上角头像 → 设置 → 安全设置 → 私人令牌 → 生成新令牌，勾选 projects 即可。
脚本是幂等的：同名 Release 已存在则复用，同名资产已上传则跳过。
"""
import argparse
import io
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
import uuid

OWNER = "luoronghui"
REPO = "soft-manager"
API = "https://gitee.com/api/v5"
GH_OWNER = "leroylrh"
GH_REPO = "armory"
GH_API = "https://api.github.com"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DIST = os.path.join(ROOT, "dist")
UA = "SoftwareHub-publisher/1.2"


def die(msg):
    print("ERROR:", msg)
    sys.exit(1)


def request(method, path, token=None, params=None, body=None, headers=None, raw=False):
    url = API + path
    if token:
        params = dict(params or {})
        params["access_token"] = token
    if params:
        url += ("&" if "?" in url else "?") + urllib.parse.urlencode(params)
    h = {"User-Agent": UA, "Accept": "application/json"}
    h.update(headers or {})
    data = None
    if body is not None:
        if isinstance(body, (dict, list)):
            data = json.dumps(body, ensure_ascii=False).encode("utf-8")
            h.setdefault("Content-Type", "application/json;charset=UTF-8")
        elif isinstance(body, str):
            data = body.encode("utf-8")
        else:
            data = body
    req = urllib.request.Request(url, data=data, headers=h, method=method)
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            txt = r.read().decode("utf-8", "replace")
            return r.status, (txt if raw else (json.loads(txt) if txt.strip() else None))
    except urllib.error.HTTPError as e:
        txt = e.read().decode("utf-8", "replace")
        try:
            return e.code, json.loads(txt)
        except Exception:
            return e.code, txt


def api_err(code, data):
    if isinstance(data, dict):
        return f"HTTP {code}: {data.get('message') or data.get('error') or data}"
    return f"HTTP {code}: {str(data)[:300]}"


def read_version():
    with io.open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f:
        m = re.search(r'^version\s*=\s*"([^"]+)"', f.read(), re.M)
    return m.group(1) if m else None


def asset_files(ver):
    # 发布 Windows MSI / Inno Setup 安装向导 + Android 三个 APK（arm64-v8a、x86_64 单独包与通用包）；便携版不随 Release 分发
    names = [
        f"Armory-{ver}-x64.msi",
        f"Armory-Setup-{ver}.exe",
        f"Armory-{ver}-android.apk",
        f"Armory-{ver}-android-arm64-v8a.apk",
        f"Armory-{ver}-android-x86_64.apk",
    ]
    return [os.path.join(DIST, n) for n in names if os.path.isfile(os.path.join(DIST, n))]


def notes_from_changelog(ver):
    """从 CHANGELOG.md 里提取该版本的「### v<ver> ...」小节（按中位版本分组）作为更新说明。"""
    try:
        with io.open(os.path.join(ROOT, "CHANGELOG.md"), encoding="utf-8") as f:
            lines = f.read().splitlines()
    except Exception:
        return ""
    out, inside = [], False
    pat = re.compile(r"^#{2,3}\s+v" + re.escape(ver) + r"(?![0-9A-Za-z._\-])")
    head = re.compile(r"^#{1,3}\s+")
    for ln in lines:
        if head.match(ln):
            if inside:
                break
            if pat.match(ln):
                inside = True
                continue
        if inside:
            out.append(ln)
    return "\n".join(out).strip()


TOKEN_FILES = (".gitee_token", ".gitee_key", "gitee_key.txt", os.path.join("tools", "gitee_token.txt"))


def load_token(cli_token):
    """令牌读取顺序：命令行 --token → 环境变量 GITEE_TOKEN → 项目内本机令牌文件（已 gitignore）。"""
    if cli_token and cli_token.strip():
        return cli_token.strip()
    env = (os.environ.get("GITEE_TOKEN") or "").strip()
    if env:
        return env
    for rel in TOKEN_FILES:
        p = os.path.join(ROOT, rel)
        if os.path.isfile(p):
            try:
                with io.open(p, encoding="utf-8-sig") as f:
                    t = f.read().strip()
                if t:
                    return t
            except Exception:
                pass
    return ""


def notes_range_from_changelog(start_ver, end_ver):
    """把 CHANGELOG.md 里 v<start_ver> ~ v<end_ver>（含）之间的所有「## vX.Y.Z」小节按版本顺序拼成更新说明。"""
    def key(v):
        return tuple(int(x) for x in re.findall(r"\d+", v))
    try:
        with io.open(os.path.join(ROOT, "CHANGELOG.md"), encoding="utf-8") as f:
            lines = f.read().splitlines()
    except Exception:
        return ""
    sections, cur, buf = [], None, []
    for ln in lines:
        if re.match(r"^#{2,3}\s+", ln):
            if cur is not None:
                sections.append((cur, "\n".join(buf).strip()))
            m = re.match(r"^#{2,3}\s+v([0-9][0-9A-Za-z._\-]*)", ln)
            cur, buf = (m.group(1) if m else None), []
        elif cur is not None:
            buf.append(ln)
    if cur is not None:
        sections.append((cur, "\n".join(buf).strip()))
    out = []
    for v, txt in sections:
        try:
            if key(start_ver) <= key(v) <= key(end_ver) and txt:
                out.append(f"## v{v}\n\n{txt}")
        except Exception:
            pass
    return "\n\n".join(out).strip()


def notes_from_git():
    try:
        out = subprocess.run(
            ["git", "log", "-12", "--pretty=format:- %h %s"],
            cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=15,
        )
        return "\n".join(l for l in out.stdout.splitlines() if l.startswith("- "))
    except Exception:
        return ""


def build_body(ver, assets, notes_since=None):
    lines = [f"## 藏器 v{ver}", "", "### 下载", ""]
    desc = {
        ".msi": "Windows Installer 简体中文安装向导（需管理员）：自动沿用旧版安装目录（找不到时默认 `Program Files\\Armory`），可在「应用和功能」中卸载/升级",
        "Setup": "Inno Setup 简体中文安装向导（推荐）：免管理员，自动沿用旧版安装目录，可自选目录，可选创建桌面快捷方式 / 开机自启动 / 完成后立即打开，可直接覆盖升级旧版",
        "arm64-v8a": "Android arm64-v8a 单独包（真机推荐）",
        "x86_64": "Android x86_64 单独包（模拟器）",
        ".apk": "Android 通用包（含 arm64-v8a + x86_64）",
    }
    for p in assets:
        n = os.path.basename(p)
        mb = os.path.getsize(p) / 1024 / 1024
        if n.endswith(".msi"):
            key = ".msi"
        elif "Setup" in n:
            key = "Setup"
        elif "arm64-v8a" in n:
            key = "arm64-v8a"
        elif "x86_64" in n:
            key = "x86_64"
        elif n.endswith(".apk"):
            key = ".apk"
        else:
            key = "便携"
        lines.append(f"- **{n}**（{mb:.2f} MB）— {desc[key]}")
    lines += ["", "> 已安装 1.2.0 及以上版本的用户：在应用内点「检查新版」，发现新版本后会弹窗并支持多线程下载安装。", ""]
    if notes_since:
        git_notes = notes_range_from_changelog(notes_since, ver) or notes_from_changelog(ver) or notes_from_git()
    else:
        git_notes = notes_from_changelog(ver) or notes_from_git()
    if git_notes:
        lines += ["### 更新说明", "", git_notes, ""]
    return "\n".join(lines)


def find_release_by_tag(tag, token):
    code, data = request("GET", f"/repos/{OWNER}/{REPO}/releases/tags/{urllib.parse.quote(tag)}", token)
    if code == 200 and isinstance(data, dict) and data.get("id"):
        return data
    return None


def upload_asset(release_id, path, token):
    boundary = "----SoftwareHub" + uuid.uuid4().hex
    name = os.path.basename(path)
    with open(path, "rb") as f:
        content = f.read()
    buf = io.BytesIO()
    buf.write(f"--{boundary}\r\n".encode())
    buf.write(f'Content-Disposition: form-data; name="file"; filename="{name}"\r\n'.encode("utf-8"))
    buf.write(b"Content-Type: application/octet-stream\r\n\r\n")
    buf.write(content)
    buf.write(f"\r\n--{boundary}--\r\n".encode())
    return request(
        "POST",
        f"/repos/{OWNER}/{REPO}/releases/{release_id}/attach_files",
        token,
        body=buf.getvalue(),
        headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
    )


GH_TOKEN_FILES = (".github_token", "github_key.txt", os.path.join("tools", "github_token.txt"))


def load_github_token(cli_token):
    """GitHub 令牌读取顺序：命令行 --github-token → GITHUB_TOKEN / GH_TOKEN → 本机令牌文件 → 应用 settings.json 的 github_token。"""
    if cli_token and cli_token.strip():
        return cli_token.strip()
    for key in ("GITHUB_TOKEN", "GH_TOKEN"):
        env = (os.environ.get(key) or "").strip()
        if env:
            return env
    for rel in GH_TOKEN_FILES:
        p = os.path.join(ROOT, rel)
        if os.path.isfile(p):
            try:
                with io.open(p, encoding="utf-8-sig") as f:
                    t = f.read().strip()
                if t:
                    return t
            except Exception:
                pass
    appdata = os.environ.get("APPDATA")
    if appdata:
        p = os.path.join(appdata, "SoftwareHub", "settings.json")
        if os.path.isfile(p):
            try:
                with io.open(p, encoding="utf-8-sig") as f:
                    t = (json.load(f).get("github_token") or "").strip()
                if t:
                    return t
            except Exception:
                pass
    return ""


def gh_request(method, url, token, body=None, headers=None):
    h = {"User-Agent": UA, "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28"}
    if token:
        h["Authorization"] = f"Bearer {token}"
    h.update(headers or {})
    data = body
    if body is not None and not isinstance(body, (bytes, bytearray)):
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        h.setdefault("Content-Type", "application/json; charset=utf-8")
    req = urllib.request.Request(url, data=data, headers=h, method=method)
    try:
        with urllib.request.urlopen(req, timeout=300) as r:
            txt = r.read().decode("utf-8", "replace")
            return r.status, (json.loads(txt) if txt.strip() else None)
    except urllib.error.HTTPError as e:
        txt = e.read().decode("utf-8", "replace")
        try:
            return e.code, json.loads(txt)
        except Exception:
            return e.code, txt


def publish_github(ver, tag, assets, body, token, dry_run=False):
    rel_url = f"{GH_API}/repos/{GH_OWNER}/{GH_REPO}/releases/tags/{urllib.parse.quote(tag)}"
    if dry_run:
        print(f"[GitHub] 将发布 {GH_OWNER}/{GH_REPO} 标签 {tag}，资产 {len(assets)} 个")
        return True
    code, rel = gh_request("GET", rel_url, token)
    rel = rel if code == 200 and isinstance(rel, dict) and rel.get("id") else None
    if rel:
        print(f"[GitHub] Release 已存在: id={rel.get('id')} {rel.get('html_url')}")
    else:
        code, rel = gh_request(
            "POST", f"{GH_API}/repos/{GH_OWNER}/{GH_REPO}/releases", token,
            body={"tag_name": tag, "name": f"藏器 {tag}", "body": body, "draft": False, "prerelease": False, "target_commitish": "main"},
        )
        if code not in (200, 201) or not isinstance(rel, dict) or not rel.get("id"):
            print("[GitHub] 创建 Release 失败 → " + api_err(code, rel))
            return False
        print(f"[GitHub] Release 已创建: id={rel.get('id')} {rel.get('html_url')}")
    rid = rel["id"]
    if (rel.get("body") or "").strip() != body.strip():
        code, upd = gh_request(
            "PATCH", f"{GH_API}/repos/{GH_OWNER}/{GH_REPO}/releases/{rid}", token,
            body={"tag_name": tag, "name": rel.get("name") or f"藏器 {tag}", "body": body, "draft": False, "prerelease": False},
        )
        if code == 200:
            print(f"[GitHub] Release 更新说明已更新: id={rid}（{len(body)} 字）")
        else:
            print("[GitHub] WARN: 更新 Release 说明失败 → " + api_err(code, upd))
    existing = {a.get("name") for a in (rel.get("assets") or [])}
    ok = 0
    for p in assets:
        name = os.path.basename(p)
        if name in existing:
            print(f"[GitHub] 已存在，跳过: {name}")
            ok += 1
            continue
        with open(p, "rb") as f:
            data = f.read()
        upload_url = f"https://uploads.github.com/repos/{GH_OWNER}/{GH_REPO}/releases/{rid}/assets?name={urllib.parse.quote(name)}"
        code, res = gh_request("POST", upload_url, token, body=data, headers={"Content-Type": "application/octet-stream"})
        if code in (200, 201):
            url = res.get("browser_download_url") if isinstance(res, dict) else ""
            print(f"[GitHub] 已上传: {name} → {url}")
            ok += 1
        else:
            print(f"[GitHub] 上传失败: {name} → {api_err(code, res)}")
    code, rel2 = gh_request("GET", rel_url, token)
    final_assets = (rel2 or {}).get("assets") or [] if isinstance(rel2, dict) else []
    print(f"[GitHub] 完成: {ok}/{len(assets)} 个资产 · Release 现有资产 {len(final_assets)} 个 · {rel.get('html_url')}")
    return ok == len(assets)


def main():
    ap = argparse.ArgumentParser(description="发布 Gitee Release 并上传 dist 安装包")
    ap.add_argument("version", nargs="?", help="版本号（默认读 Cargo.toml）")
    ap.add_argument("--token", help="Gitee 私人令牌（默认依次读环境变量 GITEE_TOKEN、项目内 .gitee_token / .gitee_key）")
    ap.add_argument("--github", action="store_true", help="同时发布 GitHub Release（leroylrh/armory）")
    ap.add_argument("--github-only", action="store_true", help="只发布 GitHub Release，不发布 Gitee")
    ap.add_argument("--github-token", help="GitHub 令牌（默认读 GITHUB_TOKEN / GH_TOKEN、本机令牌文件或应用 settings.json 的 github_token）")
    ap.add_argument("--notes-since", metavar="VER", help="把 CHANGELOG.md 里 VER ~ 当前版本的所有版本小节合并进更新说明（用于一次发布包含多个未发布版本时）")
    ap.add_argument("--dry-run", action="store_true", help="只打印将要做的事，不调用写接口")
    args = ap.parse_args()

    do_gitee = not args.github_only
    do_github = args.github or args.github_only
    token = load_token(args.token) if do_gitee else ""
    gh_token = load_github_token(args.github_token) if do_github else ""
    ver = (args.version or read_version() or "").strip().lstrip("vV")
    if not ver:
        die("无法确定版本号")
    tag = f"v{ver}"
    assets = asset_files(ver)
    if not assets:
        die(f"dist 下没有 {tag} 的产物，请先 cargo build --release 并用 ISCC / wix 打包")
    body = build_body(ver, assets, notes_since=(args.notes_since or "").strip().lstrip("vV") or None)

    if do_gitee:
        print(f"[Gitee] 仓库: {OWNER}/{REPO}  标签: {tag}  资产: {len(assets)} 个")
    if do_github:
        print(f"[GitHub] 仓库: {GH_OWNER}/{GH_REPO}  标签: {tag}  资产: {len(assets)} 个")
    for p in assets:
        print(f"  - {os.path.basename(p)} ({os.path.getsize(p) / 1024 / 1024:.2f} MB)")

    if args.dry_run:
        print("--- dry-run：未调用写接口 ---")
        print(body)
        if do_github:
            publish_github(ver, tag, assets, body, "", dry_run=True)
        return

    all_ok = True
    if do_github:
        if not gh_token:
            die("缺少 GitHub 令牌：设置环境变量 GITHUB_TOKEN，或传入 --github-token，或在应用设置中填写 GitHub 令牌")
        all_ok = publish_github(ver, tag, assets, body, gh_token) and all_ok

    if not do_gitee:
        sys.exit(0 if all_ok else 2)

    # 1) 确认远端标签存在（Release 必须挂在已有标签上）
    code, tags = request("GET", f"/repos/{OWNER}/{REPO}/tags")
    tag_names = [t.get("name") for t in tags] if isinstance(tags, list) else []
    if tag not in tag_names:
        print(f"WARN: 远端还没有标签 {tag}（先执行 git push origin {tag}）")

    if not token:
        die("缺少令牌：设置环境变量 GITEE_TOKEN，或传入 --token，或在本机项目根目录放置 .gitee_token（已在 .gitignore 中）")

    # 2) 创建或复用 Release
    rel = find_release_by_tag(tag, token)
    if rel:
        print(f"Release 已存在: id={rel.get('id')} {rel.get('html_url')}")
    else:
        code, rel = request(
            "POST",
            f"/repos/{OWNER}/{REPO}/releases",
            token,
            body={"tag_name": tag, "name": f"藏器 {tag}", "body": body, "prerelease": False, "target_commitish": "main"},
        )
        if code not in (200, 201) or not isinstance(rel, dict) or not rel.get("id"):
            die("创建 Release 失败 → " + api_err(code, rel))
        print(f"Release 已创建: id={rel.get('id')} {rel.get('html_url')}")

    rid = rel["id"] if rel else None
    # 已存在的 Release：同步更新说明（CHANGELOG.md 里的本版详细更新日志）
    if rel and (rel.get("body") or "").strip() != body.strip():
        code, upd = request(
            "PATCH",
            f"/repos/{OWNER}/{REPO}/releases/{rid}",
            token,
            body={"tag_name": tag, "name": rel.get("name") or f"藏器 {tag}", "body": body, "prerelease": False, "target_commitish": "main"},
        )
        if code == 200:
            print(f"Release 更新说明已更新: id={rid}（{len(body)} 字）")
        else:
            print("WARN: 更新 Release 说明失败 → " + api_err(code, upd))
    existing = {a.get("name") for a in (rel.get("assets") or [])}

    # 3) 上传资产（已存在同名资产则跳过）
    ok = 0
    for p in assets:
        name = os.path.basename(p)
        if name in existing:
            print(f"已存在，跳过: {name}")
            ok += 1
            continue
        code, res = upload_asset(rid, p, token)
        if code in (200, 201):
            url = res.get("browser_download_url") if isinstance(res, dict) else ""
            print(f"已上传: {name} → {url}")
            ok += 1
        else:
            print(f"上传失败: {name} → {api_err(code, res)}")

    # 4) 复核
    code, rel2 = request("GET", f"/repos/{OWNER}/{REPO}/releases/tags/{urllib.parse.quote(tag)}", token)
    final_assets = (rel2 or {}).get("assets") or [] if isinstance(rel2, dict) else []
    print(f"完成: {ok}/{len(assets)} 个资产 · Release 现有资产 {len(final_assets)} 个 · {rel.get('html_url')}")
    if ok != len(assets):
        all_ok = False
    sys.exit(0 if all_ok else 2)


if __name__ == "__main__":
    main()