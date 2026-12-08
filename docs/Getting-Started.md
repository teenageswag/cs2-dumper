# Getting Started

This guide covers building `cs2-sdk`, running the desktop GUI or CLI, and integrating generated `sdk/` files into a C++23 project.

## 1. Requirements

- **Runtime**: Windows 10 (1809+) or Windows 11 x64. No extra runtime dependencies.
- **Build**: Rust `1.97+` (edition 2024) and Visual Studio Build Tools ("Desktop development with C++" + Windows SDK).
- **C++ consumer**: Visual Studio 2022+ (`/std:c++23`) or Clang 17+ (`-std=c++23`).

## 2. Build

```powershell
cargo build --release
```

Outputs:
- `target/release/cs2-sdk.exe` — desktop GUI (no arguments) and CLI (with arguments)
- `target/release/live.exe` — loopback HTTP memory inspector (`127.0.0.1:13380`)

## 3. Generate `sdk/`

1. Launch Counter-Strike 2.
2. Run `cs2-sdk.exe` as Administrator (or configure a custom `memflow` connector).

### Desktop GUI (no arguments)

```powershell
.\target\release\cs2-sdk.exe
```

Configure parameters in `[ PARAMS ]` (auto-saved to `cs2-sdk.toml`) and press `[RUN DUMP ^R]` or `Ctrl+R`. Use `[CANCEL Esc]` or `Esc` to cancel an active run. See [Desktop GUI Guide](GUI-Guide.md).

### CLI Mode (with arguments)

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

## 4. Integrate `sdk/` into a C++23 Project

### Split Mode (default `.h` + `.cpp`)

CMake:

```cmake
file(GLOB_RECURSE CS2_SDK_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/sdk/*.cpp"
)
list(FILTER CS2_SDK_SOURCES EXCLUDE REGEX ".*/vendor/logger/.*")

target_sources(my_module PRIVATE ${CS2_SDK_SOURCES})
target_include_directories(my_module PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/sdk")
target_compile_features(my_module PRIVATE cxx_std_23)
```

Visual Studio (`.vcxproj`):
1. Set `C++ Language Standard` to ISO C++23 (`/std:c++23`).
2. Add `$(ProjectDir)sdk` to `Additional Include Directories`.
3. Add the generated `.cpp` files under `sdk/` (exclude `vendor/logger/*.cpp`).

### Header-Only Mode (`--header-only`)

1. Enable C++23 (`/std:c++23` or `-std=c++23`).
2. Add `sdk/` to include directories.
3. `#include <sdk.h>` in any translation unit.

### Preprocessor Macros

- `SDK_EXTERNAL_LOGGER` — include `<logger/logger.h>` instead of `vendor/logger/logger.h`.
- `SDK_NO_EXCEPTIONS` — disable `throw std::out_of_range` in `SchemaManager::require_offset`.

## 5. Minimal C++23 Usage

```cpp
#include <sdk.h>

bool on_attach() {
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
        int hp = pawn->get_health();
        bool scoped = pawn->is_scoped();
        Vector3 eye = pawn->get_eye_position();
        (void)hp; (void)scoped; (void)eye;
    }
}
```

## 6. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `cs2.exe:OFFLINE` in GUI top bar | Game is not running or `-p --process-name` differs | Start CS2 or update `-p --process-name` |
| Access denied when attaching | Process is not elevated for native memory reads | Run `cs2-sdk.exe` as Administrator or set `-c --connector` |
| `<expected>` / `std::formattable` error | C++ standard is below C++23 | Enable `/std:c++23` or `-std=c++23` (or use `--no-vendor-logger --no-logging`) |
| `LNK2005` duplicate symbols | `vendor/logger/*.cpp` included in build | Exclude `vendor/logger/*.cpp` |
| `std::out_of_range` on field read | `SDK::setup()` not called or field renamed | Call `SDK::setup()` first; define `SDK_NO_EXCEPTIONS` if building without exceptions |
