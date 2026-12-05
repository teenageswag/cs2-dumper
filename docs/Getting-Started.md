# Getting Started

This guide walks through building `cs2-sdk`, generating your C++23 SDK via the interactive TUI
(or `--run` headless mode), and integrating it into a CMake or Visual Studio C++23 project.

---

## 1. Prerequisites

- **Generator**: Windows 10/11 x64 + Rust toolchain (`rustup`, Rust 2024 edition / 1.85+).
- **Generated SDK consumer**: C++23 compiler — Visual Studio 2022+ (`/std:c++23`) or Clang 17+ (`-std=c++23`).

---

## 2. Build the Generator

```powershell
cargo build --release
```

Outputs:
- `target/release/cs2-sdk.exe` — main C++23 SDK generator (interactive TUI + `--run` CLI)
- `target/release/live.exe` — non-intrusive loopback HTTP memory inspector (`127.0.0.1:13380`, includes `GET /diagnose-schemas`)

---

## 3. Generate `sdk/` from a Live CS2 Process

1. Launch **Counter-Strike 2** (main menu is sufficient for schemas, interfaces, patterns, and protobufs).
2. Run `cs2-sdk.exe`:

```powershell
.\target\release\cs2-sdk.exe
```

What happens:
- On Windows, `cs2-sdk.exe` automatically requests UAC elevation (needed for read-only `PROCESS_VM_READ` via `memflow`) and opens the **interactive TUI**.
- The dump **does not start automatically** — check the top-right status badge (`● cs2.exe (PID …)` and `● Admin`).
- Press **`2`** (or `Tab`) to review/adjust settings (output mode `.h + .cpp` vs `--header-only`, output folder, language `English` / `Русский`, etc.) — changes auto-save to `cs2-sdk.toml`.
- Return to **`[1] Dashboard`** and press **`D`** (or `Enter` on *Start SDK Dump*).
- Watch the 5-stage stepper, live pattern progress bar, and scrollable log. When complete, press **`O`** to open `sdk/` in Explorer or **`4`** to inspect self-checks in the Report tab.

> See [Interactive TUI Guide](TUI-Guide.md) for every shortcut, tab, and setting.

### Non-Interactive / Script Mode (`--run`)

For `.bat` scripts, CI, or quick one-liners, pass `--run`:

```powershell
# Default split (.h + .cpp) SDK into sdk/
.\target\release\cs2-sdk.exe --run

# Header-only inline .h SDK (no .cpp files)
.\target\release\cs2-sdk.exe --run --header-only

# One .h file per schema class into a custom folder
.\target\release\cs2-sdk.exe --run --per-class-headers -o D:\MyProject\third_party\sdk

# Schema diagnostics only (writes <output>/.state/schema_diagnostics.json)
.\target\release\cs2-sdk.exe --diagnose-schemas
```

---

## 4. Integrate `sdk/` into Your C++23 Project

### Option A — Default Split Mode (`.h` + `.cpp`) — Recommended

Best for medium/large projects: SDK implementation files compile once, keeping incremental
rebuilds of your own `.cpp` files fast.

#### CMake

```cmake
file(GLOB_RECURSE CS2_SDK_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/sdk/*.cpp"
)
# vendor/logger is header-only; exclude its empty compatibility .cpp stubs
list(FILTER CS2_SDK_SOURCES EXCLUDE REGEX ".*/vendor/logger/.*")

target_sources(my_module PRIVATE ${CS2_SDK_SOURCES})
target_include_directories(my_module PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/sdk")
target_compile_features(my_module PRIVATE cxx_std_23)
```

#### Visual Studio (`.vcxproj`)

1. **C++ Standard**: `Project Properties → C/C++ → Language → C++ Language Standard` → **ISO C++23 Standard (`/std:c++23`)**.
2. **Include Path**: `C/C++ → General → Additional Include Directories` → add `$(ProjectDir)sdk`.
3. **Source Files**: add the 16 `.cpp` files under `sdk/` (`sdk.cpp`, `core/memory.cpp`,
   `schema/schema.cpp`, `interfaces/*.cpp`, `convars/convars.cpp`, `structs/*.cpp`,
   `classes/*.cpp`, `functions/*.cpp`). Do **not** add `vendor/logger/*.cpp`.

### Option B — Header-Only Mode (`--header-only`)

Zero build-system changes:
1. Enable **C++23** (`/std:c++23` or `-std=c++23`).
2. Add `sdk/` to your include directories.
3. `#include <sdk.h>` in any number of `.cpp` translation units (all inline definitions are ODR-safe).

### Optional Preprocessor Macros

Define before `#include <sdk.h>` (or via compiler `/D` / `-D`):
- `SDK_EXTERNAL_LOGGER` — include your own `<logger/logger.h>` instead of the bundled `vendor/logger/logger.h`.
- `SDK_NO_EXCEPTIONS` — disable `throw std::out_of_range` in `SchemaManager::require_offset` (returns a safe `static thread_local` zero-initialized dummy and logs the error).

---

## 5. First C++23 Program with `sdk/`

```cpp
#include <sdk.h>

bool on_attach() {
    // Initializes Interfaces, SchemaManager, ConVar cache, and Functions
    return sdk::SDK::setup();
}

void on_frame(bool menu_open) {
    using namespace sdk;

    SDK::update_local_state();
    if (Interfaces::input_system) {
        Interfaces::input_system->set_relative_mouse_mode(!menu_open);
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

Next steps:
- Read [C++23 SDK Usage Guide (Cookbook)](SDK-Usage-Guide.md) for ESP, hitboxes, traces/autowall, `CUserCmd`, `CCSGOInput`, `IEngineCvar`, and DX11 swap chain examples.
- Read [Schemas](Schemas.md) to customize field names (`overrides.toml`) and bind custom methods (`methods.toml`).

---

## 6. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `cs2.exe offline` in TUI header | Game is not running or `Target Process` differs | Start CS2 or verify `Target Process` in `[2] Settings` |
| UAC elevation failed / cancelled | User declined elevation prompt | Run from an elevated terminal or accept the UAC prompt |
| `<expected>` / `std::formattable` compile error | Project is set to C++17 or C++20 | Switch compiler to **C++23** (`/std:c++23` or `-std=c++23`) |
| `LNK2005` duplicate symbols | `vendor/logger/*.cpp` added to build, or stale files from previous mode | Exclude `vendor/logger/*.cpp`; note `cs2-sdk` auto-cleans stale SDK files on each dump |
| `std::out_of_range` when reading a field | `SDK::setup()` not called yet, or Valve renamed the field | Call `SDK::setup()` first; if building with `/EHs-` / `-fno-exceptions`, define `SDK_NO_EXCEPTIONS` |

## What the Generator Does Not Do

`cs2-sdk.exe` only opens `cs2.exe` read-only, walks its memory structures, writes the C++23 SDK
files, and exits. It never writes to game memory, injects DLLs, or installs hooks.
