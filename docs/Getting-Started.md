# Getting Started

## 1. Build the generator

```powershell
cargo build --release
```

Outputs (Rust 2024 edition, Windows):
- `target/release/cs2-sdk.exe` — main C++23 SDK generator
- `target/release/live.exe` — loopback HTTP memory inspector (`127.0.0.1:13380`, includes `GET /diagnose-schemas`)

## 2. Generate `sdk/` from a live CS2 process

1. Launch CS2.
2. Run `cs2-sdk.exe`:

```powershell
# Default: opens the interactive TUI (automatic UAC elevation; dump runs when you press D / Enter)
.\target\release\cs2-sdk.exe
```

Inside the TUI:
- **`[1] Dashboard`**: check the live `cs2.exe` PID badge and press **`D`** (or **`Enter`** on *Start SDK Dump*) to run the dump in the background with a live progress gauge and scrollable log.
- **`[2] Settings`**: toggle `Output Mode` (`Split .h+.cpp` / `Header-only .h`), `Class Layout`, `Language` (`English` / `Русский`), paths, sound, and pipeline flags — every change auto-saves to `cs2-sdk.toml`.
- **`[3] Diagnostics`** / **`[4] Report`**: inspect live `SchemaSystem` scopes, self-checks (`.state/status.json`), and `BuildReport`.

### Non-interactive / script invocations (`--run`)

```powershell
# Run dump immediately without opening the TUI
.\target\release\cs2-sdk.exe --run

# Emit header-only inline .h SDK directly
.\target\release\cs2-sdk.exe --run --header-only

# Emit one .h file per schema class into a custom directory
.\target\release\cs2-sdk.exe --run --per-class-headers -o path\to\my_project\sdk

# Inspect SchemaSystem type_scopes, !GlobalTypes, and base classes only
.\target\release\cs2-sdk.exe --diagnose-schemas
```

## 3. Integrate `sdk/` in a C++23 project

### Default split mode (`.h` + `.cpp`)

Add `sdk/` to your include path and compile the generated `.cpp` files with **C++23** (`/std:c++23` in MSVC or `-std=c++23` in Clang):

```cmake
file(GLOB_RECURSE CS2_SDK_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/sdk/*.cpp"
)
list(FILTER CS2_SDK_SOURCES EXCLUDE REGEX ".*/vendor/logger/.*")

target_sources(my_target PRIVATE ${CS2_SDK_SOURCES})
target_include_directories(my_target PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/sdk")
target_compile_features(my_target PRIVATE cxx_std_23)
```

### Header-only mode (`--header-only`)

Just add `sdk/` to your C++23 include path and `#include <sdk.h>` — no `.cpp` files are emitted.

### Minimal C++23 usage

```cpp
#include <sdk.h>

bool on_attach() {
    // One-shot initialization: Interfaces, SchemaManager, ConVars, Functions
    return sdk::SDK::setup();
}

void on_frame(bool show_cursor) {
    using namespace sdk;

    SDK::update_local_state();
    if (Interfaces::input_system) {
        Interfaces::input_system->set_relative_mouse_mode(!show_cursor);
    }

    if (!Interfaces::engine_client || !Interfaces::engine_client->is_in_game()) {
        return;
    }

    if (auto* pawn = EntitySystem::get_local_pawn()) {
        int hp      = pawn->get_health();
        bool scoped = pawn->is_scoped();
        Vector3 eye = pawn->get_eye_position();
        (void)hp; (void)scoped; (void)eye;
    }
}
```

Every generated `sdk/` folder also contains a self-contained `sdk/README.md` with examples for:
- `CCSPlayerController` / `CCSPlayerPawn` / `CCSWeapon` / `CBaseEntity` built-in helpers and `as<T>()`
- `HitboxSystem::get_hitbox_position` and `TraceManager::is_visible` / `simulate_fire_bullet`
- `CUserCmd`, `CCSGOInput`, `CViewSetup`
- `IEngineCvar::get_convar`
- `sdk::Patterns::<Module>::<CONST>` + `Memory::find_pattern`
- `SDK_EXTERNAL_LOGGER` and `SDK_NO_EXCEPTIONS`

## What the generator does not do

`cs2-sdk.exe` only opens `cs2.exe` read-only, walks its structures, emits the SDK, and exits. It never writes to game memory, injects DLLs, or installs hooks.
