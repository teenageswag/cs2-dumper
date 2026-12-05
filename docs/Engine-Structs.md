# Engine Structs

Some of the structures internal CS2 projects need most never appear in Source 2's schema
system: the input singleton (`CCSGOInput`), the per-tick command object and its 150-entry
ring (`CUserCmd` / `CUserCmdArray`), the protobuf messages serialized every tick
(`CCSGOUserCmd`, `CBaseUserCmdPB`, `CSubtickMoveStep`, `CInButtonStatePB`,
`CSGOInputHistoryEntryPB`), the camera (`CViewSetup`), and the DX11 swap chain wrapper
(`CSwapChainDx11`).

In v4.0.0 these are emitted as **real, directly usable C++23 classes/structs** under
`sdk/structs/` (implemented in `src/sdk/structs_emit.rs`), complete with compile-time
`static_assert` layout verification and pattern-resolved helper methods — zero hardcoded RVAs.

## Generated headers (`sdk/structs/`)

| File | Types | Highlights |
|---|---|---|
| `structs/utl_vector.h` | `CUtlVector<T>`, `CNetworkUtlVectorBase<T>` | Verified `sizeof == 0x18`, `size` at `+0x00`, `data` at `+0x08` |
| `structs/repeated_ptr_field.h` | `RepeatedPtrField<T>`, `Rep<T>` | Protobuf repeated pointer array (`arena`, `current_size`, `total_size`, `rep`) |
| `structs/c_user_cmd.{h,cpp}` | `CBasePB`, `CMsgQAngle`, `CMsgVector`, `CSGOInterpolationInfoPB`, `CSGOInputHistoryEntryPB`, `CInButtonStatePB`, `CSubtickMoveStep`, `CBaseUserCmdPB`, `CInButtonState`, `CCSGOUserCmd`, `CUserCmd`, `CUserCmdArray` | `CUserCmd::get_user_cmd(controller)`, `set_input_history(...)`, `CBaseUserCmdPB::create_sub_tick_move_step()`, `CUserCmdArray::get_array_commands()` — all pattern-backed via `sdk::Patterns::Client::*`, plus `static_assert(sizeof(...))` on every struct |
| `structs/c_csgo_input.{h,cpp}` | `CCSGOInput` | `get_view_angles()`, `set_view_angles(QAngle)`, `is_in_third_person()` / `set_in_third_person(bool)` (dynamic offset extracted from `CCSGOInput_ThirdPersonOffset` instruction) |
| `structs/c_view_setup.h` | `CViewSetup` | Camera FOV, origin, angles, aspect ratio, near/far planes |
| `structs/c_swap_chain_dx11.h` | `CSwapChainDx11` | `m_p_swap_chain` (`IDXGISwapChain*`) at `+0x170` with `static_assert` |

## Live protobuf drift verification (`src/checks.rs`)

Every time `cs2-sdk.exe` runs against a live `cs2.exe`, the `protobufs_vs_engine` self-check
in `src/checks.rs` reads `client.dll`'s live protobuf descriptor tables and compares every
field offset and total struct size against the hand-verified layouts in `structs/c_user_cmd.h`.
If a CS2 update shifts any protobuf field, the check fails loudly and reports the exact
struct, field, expected offset, and live offset in `.state/status.json`.
