//! Counter-Strike 2 installation & Steam library discovery + `steam.inf` parser.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Parsed fields from `game/csgo/steam.inf`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SteamInf {
    pub client_version: Option<String>,
    pub server_version: Option<String>,
    pub patch_version: Option<String>,
    pub product_name: Option<String>,
    pub app_id: Option<u32>,
    pub server_app_id: Option<u32>,
    pub source_revision: Option<String>,
    pub version_date: Option<String>,
    pub version_time: Option<String>,
    pub raw: BTreeMap<String, String>,
}

impl SteamInf {
    pub fn parse(text: &str) -> Self {
        let mut raw = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                raw.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
        Self {
            client_version: raw.get("ClientVersion").cloned(),
            server_version: raw.get("ServerVersion").cloned(),
            patch_version: raw.get("PatchVersion").cloned(),
            product_name: raw.get("ProductName").cloned(),
            app_id: raw.get("appID").and_then(|v| v.parse().ok()),
            server_app_id: raw.get("ServerAppID").and_then(|v| v.parse().ok()),
            source_revision: raw.get("SourceRevision").cloned(),
            version_date: raw.get("VersionDate").cloned(),
            version_time: raw.get("VersionTime").cloned(),
            raw,
        }
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Ok(Self::parse(&raw))
    }

    /// Canonical version tag used to bind dumps and versioned override files.
    pub fn build_tag(&self) -> Option<String> {
        self.client_version
            .clone()
            .or_else(|| self.source_revision.clone())
            .or_else(|| self.patch_version.clone())
    }
}

/// Discovered Counter-Strike 2 installation layout on disk.
#[derive(Clone, Debug)]
pub struct GameInstall {
    /// Path to `.../Counter-Strike Global Offensive/game`.
    pub game_dir: PathBuf,
    /// Optional Steam root directory (for `GameOverlayRenderer64.dll` etc.).
    pub steam_dir: Option<PathBuf>,
    pub steam_inf: Option<SteamInf>,
    /// Lowercase DLL filename -> full path on disk (deterministic order).
    pub dll_paths: BTreeMap<String, PathBuf>,
    /// Discovered VPK directory files (`csgo/pak01_dir.vpk`, `core/pak01_dir.vpk`, ...).
    pub vpk_dirs: Vec<PathBuf>,
}

impl GameInstall {
    /// Resolve CS2 from an explicit path, `CS2_GAME_DIR` env var, or Steam auto-detection.
    pub fn discover(explicit: Option<&Path>) -> Result<Self> {
        if let Some(p) = explicit {
            return Self::from_path(p);
        }
        if let Ok(env_dir) = std::env::var("CS2_GAME_DIR")
            && !env_dir.trim().is_empty()
        {
            return Self::from_path(Path::new(env_dir.trim()));
        }

        for candidate in candidate_game_dirs() {
            if is_valid_game_dir(&candidate) {
                return Self::from_path(&candidate);
            }
        }

        bail!(
            "Could not auto-detect Counter-Strike 2 installation. Pass --game-dir <path-to-CS2/game> or set CS2_GAME_DIR."
        )
    }

    /// Build a [`GameInstall`] from either `.../Counter-Strike Global Offensive` or `.../game`.
    pub fn from_path(path: &Path) -> Result<Self> {
        let game_dir = if is_valid_game_dir(path) {
            path.to_path_buf()
        } else if is_valid_game_dir(&path.join("game")) {
            path.join("game")
        } else {
            bail!(
                "{} does not look like a Counter-Strike 2 game directory (expected bin/win64 and csgo/bin/win64)",
                path.display()
            );
        };

        let steam_inf_path = game_dir.join("csgo").join("steam.inf");
        let steam_inf = SteamInf::from_file(&steam_inf_path).ok();

        let steam_dir = detect_steam_root(&game_dir);

        let mut dll_paths = BTreeMap::new();
        for sub in [
            game_dir.join("bin").join("win64"),
            game_dir.join("csgo").join("bin").join("win64"),
        ] {
            if let Ok(rd) = fs::read_dir(&sub) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
                        && let Some(fname) = p.file_name().and_then(|n| n.to_str())
                    {
                        dll_paths.insert(fname.to_ascii_lowercase(), p);
                    }
                }
            }
        }

        // Also register Steam's GameOverlayRenderer64.dll if present so DXGI overlay patterns resolve statically.
        if let Some(ref sd) = steam_dir {
            let overlay = sd.join("GameOverlayRenderer64.dll");
            if overlay.is_file() {
                dll_paths.insert("gameoverlayrenderer64.dll".to_string(), overlay);
            }
        }

        let mut vpk_dirs = Vec::new();
        for rel in ["csgo/pak01_dir.vpk", "core/pak01_dir.vpk"] {
            let vp = game_dir.join(rel);
            if vp.is_file() {
                vpk_dirs.push(vp);
            }
        }

        Ok(Self {
            game_dir,
            steam_dir,
            steam_inf,
            dll_paths,
            vpk_dirs,
        })
    }

    pub fn module_path(&self, name: &str) -> Option<&PathBuf> {
        self.dll_paths.get(&name.to_ascii_lowercase())
    }

    /// Relative display path of a module inside `game_dir` (or filename if outside `game_dir`).
    pub fn relative_module_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.game_dir)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }
}

fn is_valid_game_dir(p: &Path) -> bool {
    p.join("bin").join("win64").join("engine2.dll").is_file()
        || p.join("csgo")
            .join("bin")
            .join("win64")
            .join("client.dll")
            .is_file()
}

fn detect_steam_root(game_dir: &Path) -> Option<PathBuf> {
    // Walk ancestors of game_dir looking for steam.exe / GameOverlayRenderer64.dll
    for anc in game_dir.ancestors() {
        if anc.join("steam.exe").is_file() || anc.join("GameOverlayRenderer64.dll").is_file() {
            return Some(anc.to_path_buf());
        }
    }
    for root in steam_roots() {
        if root.join("steam.exe").is_file() || root.join("GameOverlayRenderer64.dll").is_file() {
            return Some(root);
        }
    }
    None
}

fn candidate_game_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in steam_roots() {
        out.push(
            root.join("steamapps")
                .join("common")
                .join("Counter-Strike Global Offensive")
                .join("game"),
        );
        // Parse libraryfolders.vdf for additional Steam library drives
        for vdf_rel in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
            let vdf = root.join(vdf_rel);
            if let Ok(text) = fs::read_to_string(&vdf) {
                for lib in extract_vdf_paths(&text) {
                    out.push(
                        lib.join("steamapps")
                            .join("common")
                            .join("Counter-Strike Global Offensive")
                            .join("game"),
                    );
                }
            }
        }
    }

    for common in [
        r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\game",
        r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game",
        r"E:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game",
        r"D:\Applications\Usual\Steam\steamapps\common\Counter-Strike Global Offensive\game",
    ] {
        out.push(PathBuf::from(common));
    }

    out
}

fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    {
        if let Some(p) = query_windows_steam_registry() {
            roots.push(p);
        }
    }
    for fallback in [
        r"C:\Program Files (x86)\Steam",
        r"D:\Steam",
        r"D:\Applications\Usual\Steam",
    ] {
        let p = PathBuf::from(fallback);
        if p.is_dir() && !roots.contains(&p) {
            roots.push(p);
        }
    }
    roots
}

#[cfg(windows)]
fn query_windows_steam_registry() -> Option<PathBuf> {
    // Use `reg query` without adding winreg crate dependency.
    for (key, value) in [
        (r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (r"HKCU\Software\Valve\Steam", "SteamPath"),
    ] {
        if let Ok(out) = std::process::Command::new("reg")
            .args(["query", key, "/v", value])
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if let Some(idx) = line.find("REG_SZ") {
                    let path_str = line[idx + 6..].trim();
                    if !path_str.is_empty() {
                        return Some(PathBuf::from(path_str));
                    }
                }
            }
        }
    }
    None
}

fn extract_vdf_paths(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("\"path\"") {
            let rest = rest.trim();
            if let Some(inner) = rest.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                out.push(PathBuf::from(inner.replace("\\\\", "\\")));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_inf() {
        let sample = r#"
ClientVersion=2000952
ServerVersion=2000952
PatchVersion=1.42.0.1
ProductName=cs2
appID=730
ServerAppID=2347773
SourceRevision=11314713
VersionDate=Dec 07 2026
VersionTime=13:47:54
"#;
        let inf = SteamInf::parse(sample);
        assert_eq!(inf.client_version.as_deref(), Some("2000952"));
        assert_eq!(inf.patch_version.as_deref(), Some("1.42.0.1"));
        assert_eq!(inf.app_id, Some(730));
        assert_eq!(inf.source_revision.as_deref(), Some("11314713"));
        assert_eq!(inf.build_tag().as_deref(), Some("2000952"));
    }

    #[test]
    fn extracts_vdf_library_paths() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "D:\\Applications\\Usual\\Steam"
    }
    "1"
    {
        "path"      "E:\\Games\\SteamLibrary"
    }
}
"#;
        let paths = extract_vdf_paths(vdf);
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], PathBuf::from(r"D:\Applications\Usual\Steam"));
        assert_eq!(paths[1], PathBuf::from(r"E:\Games\SteamLibrary"));
    }
}
