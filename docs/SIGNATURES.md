# Signatures

A signature is an IDA-style byte pattern that uniquely locates a function, global singleton,
or instruction site inside a CS2 module.

The signature database lives in `src/patterns/database.rs`. Every entry must match **exactly
once** in its module; ambiguous patterns fail the `patterns_unique` self-check.

## Instruction-aware synthesis (`iced-x86`)

In v4.0.0 `src/patterns/mod.rs` decodes full x86-64 instructions using **`iced-x86`** when
synthesizing runtime patterns (`pattern_synth`) and when choosing the best runtime pattern
(`PatternHit::best_runtime_pattern()`):

- Every RIP-relative memory displacement (`[rip+disp32]`, `FF 15` indirect calls, `FF 25`
  indirect jumps, SSE/AVX RIP-relative loads) is wildcarded (`? ? ? ?`).
- Every relative branch/call target (`E8`, `E9`, `0F 8x`, short `Jcc`) is wildcarded.
- Stack/struct memory displacements (`[reg+disp]`) are wildcarded to survive frame shifts.
- Synthesized patterns always end on a **whole instruction boundary** and never cut an
  instruction in half.

## Generated C++23 header (`sdk/patterns/patterns.h`)

All resolved patterns are emitted as `inline constexpr std::string_view` constants inside
`namespace sdk::Patterns::<PascalModule>`:

```cpp
#include <sdk.h>

void* find_create_move() {
    return sdk::Memory::find_pattern("client.dll", sdk::Patterns::Client::CREATE_MOVE);
}

void* find_csgo_input() {
    auto* match = sdk::Memory::find_pattern("client.dll", sdk::Patterns::Client::P_CSGO_INPUT_INSTANCE);
    return match ? sdk::Memory::resolve_relative_address(match, 3, 7) : nullptr;
}
```

## Resolve kinds

Patterns are scanned in the module's `.text` section (falling back to `.rdata` / full image
for data patterns):

| `resolve` | Database constant | Used for | Target RVA |
|---|---|---|---|
| `raw` | `NONE` | Function prologues, inline patch/offset sites | `match + extra_off` |
| `rel32` | `REL32_1` | `E8` call / `E9` jmp to target function | `match + rel_off + 4 + int32(match + rel_off)` |
| `riprel` | `RIPREL_3` (`RIPREL_2`) | RIP-relative `lea`/`mov` to global singleton (`p*`) | `match + rel_off + 4 + int32(match + rel_off)` |

## Internal state (`.state/patterns.json`)

Every run writes resolved RVAs, 24-byte prologues (`bytes`), synthesized patterns
(`pattern_synth`), and any `healed_from` records to `<out>/.state/patterns.json` for
automatic prologue-based self-healing across CS2 updates (see
[Status and Self-Healing](Status-and-Self-Healing.md)).

## Binding signatures to C++ class methods (`methods.toml`)

Class methods are **never** guessed from raw Hex-Rays prototypes. To emit a typed method on a
schema class, declare it explicitly in `methods.toml` (or on the `Pattern` entry):

```toml
[[method]]
signature = "C_BaseEntity_UpdateSubclass"
class = "C_BaseEntity"
module = "client"
method = "update_subclass"
ret = "void"
args = []
```

Supported flags: `is_static = true`, `is_const = true`, and `is_vfunc = true` (which resolves
the vtable slot dynamically against `VTableMap` at dump time).
