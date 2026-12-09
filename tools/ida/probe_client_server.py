"""Deep targeted IDAPython probe for client.dll.i64 / server.dll.i64.

Extracts verified Hex-Rays pseudocode snippets, xrefs, and raw bytes for key
Source 2 engine hooks and managers without fabricating any names or offsets:
  - CreateEntityByName_Client disambiguation (0x15b33b0 vs 0x16f1030)
  - dwViewMatrix (0x25643D0) & dwViewRender (0x2564D98) xrefs -> GetMatricesForView
  - CViewRender vtable (0x1C7CB68) full slot inspection
  - CGameEventManager vtable (0x1C31FF8) full slot inspection -> FireEventClientSide
  - Source2ClientPrediction001 InterfaceReg / create_fn binding
  - pClientMode (0x25722C0) & pGameTraceManager (0x2221B10) xrefs
  - CCSGOInput (0x1C9D4B0) & CGameEntitySystem (0x1C2F0E0) slot summaries
"""
import json
import os

import idaapi
import idautils
import idc
import ida_bytes
import ida_funcs
import ida_hexrays
import ida_name
import ida_search

idaapi.auto_wait()
HEXRAYS_OK = bool(ida_hexrays.init_hexrays_plugin())
BASE = idaapi.get_imagebase()


def read_cstr(ea, max_len=256):
    raw = ida_bytes.get_bytes(ea, max_len)
    if not raw:
        return None
    nul = raw.find(b"\x00")
    if nul == -1:
        return None
    return raw[:nul].decode("utf-8", errors="replace")


def decompile_snippet(ea, max_lines=35):
    fn = ida_funcs.get_func(ea)
    start = fn.start_ea if fn else ea
    raw = ida_bytes.get_bytes(start, 32) or b""
    info = {
        "rva": hex(start - BASE),
        "name": ida_name.get_name(start) or "",
        "bytes32": " ".join(f"{b:02X}" for b in raw),
        "strings": [],
        "proto": None,
        "pseudocode": None,
    }
    if fn:
        seen = set()
        for head in idautils.Heads(fn.start_ea, fn.end_ea):
            for xr in idautils.DataRefsFrom(head):
                s = read_cstr(xr, 128)
                if s and len(s) >= 3 and all(0x20 <= ord(c) < 0x7F for c in s):
                    if s not in seen:
                        seen.add(s)
                        info["strings"].append(s)
                        if len(info["strings"]) >= 12:
                            break
    if HEXRAYS_OK:
        try:
            cf = ida_hexrays.decompile(start)
            if cf:
                lines = str(cf).splitlines()
                info["proto"] = lines[0].strip() if lines else None
                info["pseudocode"] = "\n".join(lines[:max_lines])
        except Exception as e:
            info["error"] = str(e)
    return info


def inspect_vtable(vt_rva, count, max_lines=25):
    vt_ea = BASE + vt_rva
    slots = []
    for idx in range(count):
        fn_ea = ida_bytes.get_qword(vt_ea + idx * 8)
        sn = decompile_snippet(fn_ea, max_lines=max_lines)
        sn["index"] = idx
        slots.append(sn)
    return slots


def inspect_global_xrefs(rva, limit=12, max_lines=30):
    ea = BASE + rva
    seen_fns = set()
    out = []
    for xr in idautils.XrefsTo(ea):
        fn = ida_funcs.get_func(xr.frm)
        start = fn.start_ea if fn else xr.frm
        if start in seen_fns:
            continue
        seen_fns.add(start)
        sn = decompile_snippet(start, max_lines=max_lines)
        sn["xref_rva"] = hex(xr.frm - BASE)
        out.append(sn)
        if len(out) >= limit:
            break
    return out


def find_string_ea(needle):
    for s in idautils.Strings():
        if str(s) == needle:
            return s.ea
    return None


def inspect_interface_reg(iface_name):
    ea = find_string_ea(iface_name)
    if ea is None:
        return {"error": f"string {iface_name} not found"}
    res = {"string_rva": hex(ea - BASE), "xrefs": []}
    for xr in idautils.XrefsTo(ea):
        fn = ida_funcs.get_func(xr.frm)
        entry = {"xref_rva": hex(xr.frm - BASE)}
        if fn:
            entry["func"] = decompile_snippet(fn.start_ea, max_lines=30)
        else:
            # Data xref (InterfaceReg struct: +0 create_fn, +8 name, +16 next)
            create_fn = ida_bytes.get_qword(xr.frm - 8)
            entry["data_create_fn_rva"] = hex(create_fn - BASE) if create_fn > BASE else hex(create_fn)
            if create_fn > BASE:
                entry["create_fn"] = decompile_snippet(create_fn, max_lines=30)
        res["xrefs"].append(entry)
    return res


def main():
    mod = os.path.basename(idaapi.get_input_file_path()).lower()
    out = {"module": mod, "image_base": hex(BASE), "hexrays": HEXRAYS_OK}

    if "client" in mod:
        out["create_entity_by_name_candidates"] = {
            "0x15b33b0": decompile_snippet(BASE + 0x15B33B0, max_lines=50),
            "0x16f1030": decompile_snippet(BASE + 0x16F1030, max_lines=50),
        }
        out["dwViewMatrix_xrefs"] = inspect_global_xrefs(0x25643D0, limit=15, max_lines=40)
        out["dwViewRender_xrefs"] = inspect_global_xrefs(0x2564D98, limit=10, max_lines=30)
        out["pClientMode_xrefs"] = inspect_global_xrefs(0x25722C0, limit=8, max_lines=25)
        out["pGameTraceManager_xrefs"] = inspect_global_xrefs(0x2221B10, limit=8, max_lines=25)
        out["CViewRender_vtable"] = inspect_vtable(0x1C7CB68, 22, max_lines=35)
        out["CGameEventManager_vtable"] = inspect_vtable(0x1C31FF8, 16, max_lines=30)
        out["Source2ClientPrediction001"] = inspect_interface_reg("Source2ClientPrediction001")
        out["Source2ClientPrediction001_create_fn"] = decompile_snippet(BASE + 0xBF2470, max_lines=30)
        out["GetMatricesForView_candidate"] = decompile_snippet(BASE + 0x3B7D60, max_lines=45)
        out["CRenderGameSystem_vtable_hits"] = [
            {"index": i, "rva": hex(ida_bytes.get_qword(BASE + 0x1B0C6A0 + i * 8) - BASE)}
            for i in range(67)
            if (ida_bytes.get_qword(BASE + 0x1B0C6A0 + i * 8) - BASE) == 0x3B7D60
        ]
        out["ClientModeCSNormal_vtable"] = inspect_vtable(0x1C9F5B0, 42, max_lines=15)
        out["CCSGOInput_vtable"] = inspect_vtable(0x1C9D4B0, 33, max_lines=15)
        out["CGameEntitySystem_vtable"] = inspect_vtable(0x1C2F0E0, 24, max_lines=15)
    elif "server" in mod:
        out["CGameEventManager_vtable"] = inspect_vtable(0x193D778, 16, max_lines=30)
        out["CSource2GameEntities_vtable"] = inspect_vtable(0x1984C18, 18, max_lines=20)
        out["CSource2GameClients_vtable"] = inspect_vtable(0x19862F8, 46, max_lines=15)

    out_path = os.environ.get("IDA_OUT_JSON", mod + ".probe.json")
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=2)


if __name__ == "__main__":
    try:
        main()
    finally:
        idc.qexit(0)
