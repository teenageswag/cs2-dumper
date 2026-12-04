# Getting Started

## 1. Build the generator

```powershell
cargo build --release
```

Outputs (Rust 2024 edition, Windows):
- `target/release/cs2-sdk.exe` — main SDK generator
- `target/release/live.exe` — loopback HTTP memory inspector (`127.0.0.1:13380`, includes `GET /diagnose-schemas`)

## 2. Generate `sdk/` from a live CS2 process

1. Launch CS2 (join a local/practice match for full weapon catalogue coverage).
2. Run:

```powershell
.\target\release\cs2-sdk.exe
```

Console behavior:
- **Launched from a console** (`PowerShell`, `cmd`, Windows Terminal): runs directly in your parent console (if the console is not elevated, `cs2-sdk.exe` requests UAC and attaches the elevated output back to your console).
- **Double-clicked as `.exe`**: opens its own window and keeps it open at the end until you press **`ESC`**.

### Useful invocations

```powershell
# Inspect SchemaSystem type_scopes, !GlobalTypes, and base classes only
.\target\release\cs2-sdk.exe --diagnose-schemas

# Emit both the new C++20 sdk/ tree AND the legacy include/ JSON contract
.\target\release\cs2-sdk.exe --legacy-json

# Emit only the legacy v2.1.x include/ tree
.\target\release\cs2-sdk.exe --format legacy
```

## 3. Use `sdk/` in a C++20 project

Add `sdk/` to your include paths (`-Isdk` / `/I sdk`) with `-std=c++20` / `/std:c++20` and include one header:

```cpp
#include <sdk.hpp>

bool on_attach() {
    // One-shot initialization: interfaces, EntitySystem, SchemaManager, ConVar cache
    if (!sdk::setup()) {
        return false;
    }

    sdk::Interfaces::input_system->SetRelativeMouseMode(false);

    if (sdk::Interfaces::engine_client->is_in_game()) {
        if (auto* pawn = sdk::EntitySystem::get_local_pawn()) {
            int hp      = pawn->get_health();
            bool scoped = pawn->is_scoped();
            (void)hp; (void)scoped;
        }
    }
    return true;
}
```

Every generated `sdk/` folder also contains a self-contained `sdk/README.md` with examples for:
- `CCSPlayerController` / `C_CSPlayerPawn` / `CGameSceneNode` / `CPlayer_WeaponServices`
- `CInputSystem::SetRelativeMouseMode`, `CPanoramaUIEngine::GetUIEngine`, `CEnginePVSManager::SetPvsEnabled`
- `patterns.hpp` + `sdk::find()`
- `engine/ccsgoinput.h` and `offsets.hpp`
- `overrides.toml`, `methods.toml`, `names.lock.toml`, and pluggable `SchemaManager`

## What the generator does not do

`cs2-sdk.exe` only opens `cs2.exe` read-only, walks its structures, emits the SDK headers, and exits. It never writes to game memory, injects DLLs, or installs hooks.
