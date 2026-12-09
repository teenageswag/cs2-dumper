"""Reproducible headless IDA Pro 9.x / 8.x orchestrator for CS2 DLL research.

Locates `idat.exe` / `idat64.exe` and Counter-Strike 2 binaries automatically,
runs `tools/ida/analyze_module.py` in batch mode with `.i64` caches stored in
a temporary folder (never polluting the Steam directory), and writes JSON
reports under `tools/ida/out/<build>/`.

Usage:
    python tools/ida/run_ida_analysis.py
    python tools/ida/run_ida_analysis.py --modules inputsystem.dll,rendersystemdx11.dll
    python tools/ida/run_ida_analysis.py --generate-overrides
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile

REPO = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
ANALYZE_SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "analyze_module.py")

# Focus targets per Source 2 subsystem DLL (matches P0/P1 priorities).
DEFAULT_TARGETS = {
    "inputsystem.dll": ["CInputSystem", "CInputStackSystem"],
    "localize.dll": ["CLocalize"],
    "resourcesystem.dll": ["CResourceSystem"],
    "schemasystem.dll": ["CSchemaSystem"],
    "materialsystem2.dll": ["CMaterialSystem2", "CMaterial2"],
    "rendersystemdx11.dll": ["CRenderDeviceDx11", "CRenderDeviceMgrDx11", "CTextureDx11", "CSwapChainBase"],
    "scenesystem.dll": ["CSceneSystem", "CSceneWorld", "CSceneObject", "CSceneAnimatableObject"],
    "panorama.dll": ["panorama::CUIEngine", "panorama::CUIEngineSource2", "panorama::CUIPanel", "CPanoramaUIEngine"],
    "panoramauiclient.dll": ["CPanoramaUIClient", "CUIEngineClient"],
    "networksystem.dll": ["CNetworkSystem"],
    "filesystem_stdio.dll": ["CFileSystem_Stdio"],
    "animationsystem.dll": ["CAnimationSystem", "CAnimationSystemUtils"],
    "soundsystem.dll": ["CSoundSystem"],
    "engine2.dll": ["CEngineClient", "CSource2EngineToClient", "CNetworkClientService", "CGameResourceService", "CGameEventSystem"],
}

# Large gameplay DLL targets (use --i64-dir with pre-built .i64 databases or --timeout 1800).
LARGE_TARGETS = {
    "client.dll": [
        "CSource2Client",
        "CPrediction",
        "CCSGOInput",
        "CGameEntitySystem",
        "CViewRender",
        "CRenderGameSystem",
        "ClientModeCSNormal",
        "CGameEventManager",
        "CCSInventoryManager",
        "CCSPlayerInventory",
        "CGCClientSystem",
        "CPredictionGameSystem",
        "CCSGameConfiguration",
        "CCsgoClientUI",
        "CGameClientExports",
        "CClientBugBugService",
        "CEmptyWorldService",
        "CClientToolsInfo",
        "CSkeletonInstance",
        "CModelState",
        "C_CSGameRules",
    ],
    "server.dll": [
        "CSource2Server",
        "CSource2GameClients",
        "CSource2GameEntities",
        "CGameEntitySystem",
        "CGameEventManager",
        "CCSGameRules",
        "CCSGameConfiguration",
        "CCSHLTVDirector",
        "CCSInventoryManager",
        "CCSPlayerInventory",
        "CGCClientSystem",
        "CServerEntitySubclassUtils",
        "CCustomNavGenSystem",
        "CNavGameTest",
        "CServerToolsInfo",
        "CEmptyWorldService",
        "CSkeletonInstance",
    ],
}

CSGO_DLLS = {"client.dll", "server.dll", "host.dll", "matchmaking.dll", "modtools.dll"}


def find_idat():
    env = os.environ.get("IDA_PATH")
    if env and os.path.isfile(env):
        return env
    for name in ("idat64.exe", "idat.exe"):
        found = shutil.which(name)
        if found:
            return found
    candidates = [
        r"D:\Applications\Utilities\IDA Pro\idat.exe",
        r"D:\Applications\Utilities\IDA Pro\idat64.exe",
        r"C:\Program Files\IDA Professional 9.3\idat.exe",
        r"C:\Program Files\IDA Professional 9.0\idat.exe",
        r"C:\Program Files\IDA Pro 8.4\idat64.exe",
        r"C:\Program Files\IDA Pro 8.3\idat64.exe",
    ]
    for c in candidates:
        if os.path.isfile(c):
            return c
    return None


def find_game_dir(explicit=None):
    if explicit and os.path.isdir(explicit):
        return explicit
    env = os.environ.get("CS2_GAME_DIR")
    if env and os.path.isdir(env):
        return env
    candidates = [
        r"D:\Applications\Usual\Steam\steamapps\common\Counter-Strike Global Offensive\game",
        r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\game",
        r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game",
    ]
    for c in candidates:
        if os.path.isfile(os.path.join(c, "bin", "win64", "engine2.dll")):
            return c
    return None


def read_build_tag(game_dir):
    inf = os.path.join(game_dir, "csgo", "steam.inf")
    if os.path.isfile(inf):
        for line in open(inf, encoding="utf-8", errors="replace"):
            if line.strip().startswith("ClientVersion="):
                return line.strip().split("=", 1)[1].strip()
    return "unknown"


def dll_path(game_dir, module):
    sub = os.path.join("csgo", "bin", "win64") if module.lower() in CSGO_DLLS else os.path.join("bin", "win64")
    return os.path.join(game_dir, sub, module)


def resolve_existing_i64(i64_dir, cache_dir, module):
    """Find an existing pre-analyzed .i64 in --i64-dir or cache_dir."""
    candidates = []
    if i64_dir:
        candidates.append(os.path.join(i64_dir, module + ".i64"))
        candidates.append(os.path.join(i64_dir, os.path.splitext(module)[0] + ".i64"))
    candidates.append(os.path.join(cache_dir, module + ".i64"))
    for c in candidates:
        if os.path.isfile(c):
            return c
    return None


def run_module(idat, game_dir, cache_dir, out_dir, module, targets, timeout_s=300, i64_dir=None, max_decompile=256):
    existing_i64 = resolve_existing_i64(i64_dir, cache_dir, module)
    path = dll_path(game_dir, module)
    if not existing_i64 and not os.path.isfile(path):
        print(f"[SKIP] {module}: not found at {path}")
        return None
    out_json = os.path.join(out_dir, module.replace(".dll", ".json"))
    i64_path = existing_i64 or os.path.join(cache_dir, module + ".i64")
    env = os.environ.copy()
    env["IDA_OUT_JSON"] = out_json
    env["IDA_TARGET_CLASSES"] = ",".join(targets)
    env["IDA_MAX_DECOMPILE"] = str(max_decompile)
    if existing_i64:
        cmd = [idat, "-A", f"-S{ANALYZE_SCRIPT}", existing_i64]
        print(f"[IDA] analyzing {module} from existing i64 ({existing_i64}, {len(targets)} target classes)...")
    else:
        cmd = [idat, "-A", f"-o{i64_path}", f"-S{ANALYZE_SCRIPT}", path]
        print(f"[IDA] analyzing {module} ({len(targets)} target classes)...")
    res = subprocess.run(cmd, env=env, timeout=timeout_s, capture_output=True, text=True)
    if res.returncode != 0 or not os.path.isfile(out_json):
        print(f"[ERR] {module}: rc={res.returncode} stderr={res.stderr[:200]}")
        return None
    data = json.load(open(out_json, encoding="utf-8"))
    print(
        f"[OK]  {module}: hexrays={data.get('hexrays_enabled')} "
        f"total_rtti_vtables={data.get('total_rtti_vtables')} "
        f"analyzed={len(data.get('analyzed_classes', []))}"
    )
    return data


def main():
    ap = argparse.ArgumentParser(description="Headless IDA Pro research runner for CS2 DLLs")
    ap.add_argument("--idat", help="Explicit path to idat.exe / idat64.exe")
    ap.add_argument("--game-dir", help="Explicit path to CS2 game/ directory")
    ap.add_argument("--i64-dir", help="Directory containing pre-analyzed .i64 databases (e.g. client.dll.i64)")
    ap.add_argument("--modules", help="Comma-separated subset of DLLs to analyze")
    ap.add_argument("--include-large", action="store_true", help="Include client.dll and server.dll targets")
    ap.add_argument("--max-decompile", type=int, default=256, help="Max virtual methods to decompile per class")
    ap.add_argument("--timeout", type=int, default=300, help="Per-module timeout in seconds")
    args = ap.parse_args()

    idat = args.idat or find_idat()
    if not idat:
        print("ERROR: IDA Pro (idat.exe / idat64.exe) not found. Set IDA_PATH or pass --idat.", file=sys.stderr)
        sys.exit(1)

    game_dir = find_game_dir(args.game_dir)
    if not game_dir:
        print("ERROR: CS2 game directory not found. Set CS2_GAME_DIR or pass --game-dir.", file=sys.stderr)
        sys.exit(1)

    i64_dir = args.i64_dir or os.environ.get("IDA_I64_DIR")
    build = read_build_tag(game_dir)
    out_dir = os.path.join(REPO, "tools", "ida", "out", build)
    cache_dir = os.path.join(tempfile.gettempdir(), f"cs2_ida_cache_{build}")
    os.makedirs(out_dir, exist_ok=True)
    os.makedirs(cache_dir, exist_ok=True)

    all_targets = dict(DEFAULT_TARGETS)
    all_targets.update(LARGE_TARGETS)

    if args.modules:
        selected = [m.strip() for m in args.modules.split(",") if m.strip()]
    else:
        selected = list(DEFAULT_TARGETS.keys())
        if args.include_large:
            selected.extend(LARGE_TARGETS.keys())

    summary = {"build": build, "idat": idat, "modules": {}}
    for mod in selected:
        targets = all_targets.get(mod, [])
        data = run_module(
            idat,
            game_dir,
            cache_dir,
            out_dir,
            mod,
            targets,
            timeout_s=args.timeout,
            i64_dir=i64_dir,
            max_decompile=args.max_decompile,
        )
        if data:
            summary["modules"][mod] = {
                "total_rtti_vtables": data.get("total_rtti_vtables", 0),
                "analyzed_classes": [c["class_name"] for c in data.get("analyzed_classes", [])],
            }

    with open(os.path.join(out_dir, "summary.json"), "w", encoding="utf-8") as f:
        json.dump(summary, f, indent=2)
    print(f"Saved IDA research summary to {os.path.join(out_dir, 'summary.json')}")


if __name__ == "__main__":
    main()
