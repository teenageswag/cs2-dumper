# Status and Self-Healing

Two things make a dump trustworthy after a CS2 update: knowing immediately if anything
drifted, and re-anchoring signatures whose function only moved.

## `.state/status.json` — self-checks

After generating `sdk/`, `cs2-sdk` runs live self-checks (`src/checks.rs`) and writes
`<out>/.state/status.json`. Any check with `status: "fail"` makes the dumper exit with
code `1` so broken output cannot slip through silently.

| Check | What it catches | Fails the run |
|---|---|---|
| `signatures_resolve` | Database entries that did not match on this build (listed by name) | no (warn) |
| `patterns_unique` | A pattern matching more than once in its module | yes |
| `patterns_healed` | Entries re-anchored from previous prologue bytes (should be copied back into `database.rs`) | no (warn) |
| `global_twins` | Classic `dwXxx` globals and `pXxx` signature globals (`dwGameRules` ↔ `pGameRules`, `dwCSGOInput` ↔ `pCSGOInputInstance`, `dwLocalPlayerController` ↔ `pLocalPlayerController`, …) must resolve to the exact same address | yes |
| `globals_in_data` | Every module-relative global must land in `.data` / `.bss` / `.didat` (not `.text` or `.rdata`) | yes |
| `function_prologues` | Function targets should sit right after padding (`int3` / `ret` / `0x00`); deliberate instruction sites in `SITES` are exempt | no (warn) |
| `globals_not_code` | `pXxx` signature globals must never resolve into `.text` | yes |
| `protobufs_vs_engine` | Every field offset and size of the hand-verified protobuf structs in `structs/c_user_cmd.h` (`CCSGOUserCmdPB`, `CBaseUserCmdPB`, `CSubtickMoveStep`, `CInButtonStatePB`, `CCSGOInputHistoryEntryPB`, `CSGOInterpolationInfoPB`, `CMsgQAngle`, `CMsgVector`) must match live `client.dll` protobuf descriptors | yes |

`client_version` and `patch_version` are read from CS2's `steam.inf` and recorded alongside
`build_number` in `.state/status.json`.

## Self-healing — signatures that only moved

1. `cs2-sdk` loads the previous dump's `<out>/.state/patterns.json` (or `--previous <dir>`),
   where each found function carries its 24-byte prologue (`bytes`).
2. When a database pattern breaks on a new build, those 24 bytes are searched in the new
   module's `.text`. A unique hit sitting right after padding means the function only moved.
3. The `iced-x86` synthesizer generates a fresh, unique, instruction-aligned pattern at that
   address, emits it directly into `sdk/patterns/patterns.h`, and records `healed_from` in
   `.state/patterns.json` and `.state/status.json`.
4. Run `py tools/verify/heal.py --apply` to copy the healed patterns back into
   `src/patterns/database.rs`.

## Maintainer tools — `tools/verify/`

| Tool | What it does |
|---|---|
| `dbscan.py` | Rescans `src/patterns/database.rs` against CS2 DLLs on disk without a live process |
| `genpat.py` | Generates unique instruction-aligned patterns for a given module + RVA |
| `heal.py` | Copies self-healed patterns from `.state/patterns.json` into `src/patterns/database.rs` |
