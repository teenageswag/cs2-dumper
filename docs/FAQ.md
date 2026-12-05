# FAQ

**Why didn't the dump start automatically when I opened `cs2-sdk.exe`?**
Since v4.1.0, `cs2-sdk.exe` opens an interactive TUI so you can check the live `cs2.exe`
status, adjust settings (saved automatically to `cs2-sdk.toml`), and press **`D`** or
**`Enter`** to start a dump on demand. To run immediately in a script or CI, pass `--run`.

**Can I change the TUI language?**
Yes — open the **`[2] Settings`** tab and toggle **`Language`** (`English` ↔ `Русский`).
The change applies immediately and is auto-saved to `cs2-sdk.toml`.

**Which C++ standard does the generated SDK require?**
**C++23** (`/std:c++23` in MSVC or `-std=c++23` in Clang), primarily because of the bundled
`vendor/logger/` (`std::expected`, `std::formattable`). Both default split mode (`.h + .cpp`)
and `--header-only` compile cleanly under `clang++ -std=c++23 -Wall -Wextra -Werror`.

**Should I use default `.h + .cpp` mode or `--header-only`?**
- **Default (`.h + .cpp`)**: fastest incremental builds in larger projects — just add the
  generated `.cpp` files (excluding `vendor/logger/*.cpp`) to your CMake/Visual Studio target.
- **`--header-only`**: zero build-system setup — add `sdk/` to your include path and
  `#include <sdk.h>` from any number of translation units (ODR-safe).

**Can I replace the bundled logger with my own?**
Yes. Define `#define SDK_EXTERNAL_LOGGER` before `#include <sdk.h>` (or pass
`-DSDK_EXTERNAL_LOGGER`), and `core/log.h` will include `<logger/logger.h>` from your
project's include path instead of `vendor/logger/logger.h`.

**What happens if a schema field is missing at runtime after a CS2 update?**
`SchemaManager::require_offset` logs the missing `(module, class, field)` and throws
`std::out_of_range` instead of silently reading `this + 0`. If your project builds without C++
exceptions, pass `-DSDK_NO_EXCEPTIONS` and the SDK returns a safe `static thread_local`
zero-initialized dummy value instead.

**Do I need to re-dump after every small CS2 patch?**
Usually no. Schema offsets, ConVars, interfaces, and runtime functions are resolved at
runtime via `SchemaManager`, `CreateInterface`, and `iced-x86`-synthesized patterns in
`sdk::Patterns::*`. You only need to re-dump when Valve changes a function's prologue enough
to break a pattern, adds new schema classes/fields you want to access, or changes a protobuf
engine struct layout.

**Why does `cs2-sdk.exe` need administrator rights?**
It opens `cs2.exe` read-only through `memflow`, which requires `PROCESS_VM_READ` on a process
it does not own. It never writes to game memory, injects DLLs, or installs hooks.

**Where did `--format legacy` / `--legacy-json` / `include/` go?**
Removed in v4.0.0. `cs2-sdk` now focuses exclusively on generating a clean, ergonomic,
update-resilient C++23 SDK.

**Can I use this in my project?**
Yes — MIT license.
