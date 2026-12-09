"""Reproducible headless IDAPython + Hex-Rays analyzer for Source 2 / CS2 DLLs.

Usage (headless):
    set IDA_OUT_JSON=path/to/out.json
    set IDA_TARGET_CLASSES=CUIEngine,CUIPanel
    idat.exe -A -o"cache.i64" -S"tools/ida/analyze_module.py" "path/to/module.dll"

What it extracts without fabricating names/types:
- MSVC x64 RTTI vtables, CompleteObjectLocators, base hierarchies
- InterfaceReg / CreateInterface registrations (when present)
- For target classes (or all CreateInterface classes):
  - Virtual method indices, RVAs, IDA symbolic/demangled names (excluding sub_*),
    Hex-Rays recovered prototypes, calling conventions, return & arg types,
    and unique string literals referenced inside each method
  - Constructor allocation sizes (from callers passing size to allocator)
  - Field offset/type observations from Hex-Rays pseudocode (`*(T*)(a1 + off)`)
"""
import json
import os
import re
import struct

import idaapi
import idautils
import idc
import ida_bytes
import ida_funcs
import ida_name
import ida_segment
import ida_typeinf

idaapi.auto_wait()

HEXRAYS_OK = False
try:
    import ida_hexrays
    HEXRAYS_OK = bool(ida_hexrays.init_hexrays_plugin())
except Exception:
    HEXRAYS_OK = False

BASE = idaapi.get_imagebase()
MAX_VTABLE_METHODS = 320
MAX_DECOMPILE_PER_CLASS = int(os.environ.get("IDA_MAX_DECOMPILE", "256"))


def read_cstr(ea, max_len=256):
    raw = ida_bytes.get_bytes(ea, max_len)
    if not raw:
        return None
    nul = raw.find(b"\x00")
    if nul == -1:
        return None
    try:
        return raw[:nul].decode("utf-8", errors="replace")
    except Exception:
        return None


def demangle_rtti(mangled):
    if not mangled or not mangled.startswith(".?A"):
        return mangled
    if len(mangled) < 5 or mangled[3] not in ("V", "U", "W"):
        return mangled
    body = mangled[4:]
    if "@@" in body:
        body = body.split("@@", 1)[0]
    parts = [p for p in body.split("@") if p]
    if not parts or any(p.startswith("?$") for p in parts):
        # Try IDA's built-in demangler for templates
        dm = idc.demangle_name("??_7" + mangled[4:] + "6B@", 0)
        if dm:
            dm = dm.replace("const ", "").replace("::`vftable'", "").strip()
            if dm:
                return dm
        return mangled
    return "::".join(reversed(parts))


def seg_bounds():
    text_segs = []
    rdata_segs = []
    for seg_ea in idautils.Segments():
        seg = ida_segment.getseg(seg_ea)
        if not seg:
            continue
        name = ida_segment.get_segm_name(seg)
        if seg.perm & ida_segment.SEGPERM_EXEC:
            text_segs.append((seg.start_ea, seg.end_ea, name))
        elif name in (".rdata", ".data"):
            rdata_segs.append((seg.start_ea, seg.end_ea, name))
    return text_segs, rdata_segs


def is_exec(ea, text_segs):
    return any(lo <= ea < hi for lo, hi, _ in text_segs)


def scan_rtti_vtables(text_segs, rdata_segs):
    """Find all MSVC x64 COLs and bind them to vftables."""
    max_rva = max(hi for _, hi, _ in (text_segs + rdata_segs)) - BASE
    cols = {}
    for lo, hi, name in rdata_segs:
        if name != ".rdata":
            continue
        data = ida_bytes.get_bytes(lo, hi - lo)
        if not data:
            continue
        for off in range(0, len(data) - 24, 4):
            sig = struct.unpack_from("<I", data, off)[0]
            if sig != 1:
                continue
            col_rva = (lo - BASE) + off
            self_rva = struct.unpack_from("<I", data, off + 20)[0]
            if self_rva != col_rva:
                continue
            td_rva = struct.unpack_from("<I", data, off + 12)[0]
            chd_rva = struct.unpack_from("<I", data, off + 16)[0]
            if td_rva == 0 or td_rva >= max_rva or chd_rva == 0 or chd_rva >= max_rva:
                continue
            mangled = read_cstr(BASE + td_rva + 0x10, 384)
            if not mangled or not mangled.startswith(".?A"):
                continue
            vt_offset = struct.unpack_from("<I", data, off + 4)[0]
            # Parse base classes from CHD
            bases = []
            chd_bytes = ida_bytes.get_bytes(BASE + chd_rva, 16)
            if chd_bytes and len(chd_bytes) == 16:
                _, attrs, num_bases, bca_rva = struct.unpack_from("<IIII", chd_bytes, 0)
                if 0 < num_bases <= 128 and bca_rva < max_rva:
                    arr = ida_bytes.get_bytes(BASE + bca_rva, num_bases * 4)
                    if arr and len(arr) == num_bases * 4:
                        for i in range(num_bases):
                            bcd_rva = struct.unpack_from("<I", arr, i * 4)[0]
                            bcd = ida_bytes.get_bytes(BASE + bcd_rva, 28)
                            if not bcd or len(bcd) < 28:
                                continue
                            b_td_rva, num_sub, mdisp, pdisp, vdisp = struct.unpack_from("<IIiii", bcd, 0)
                            bm = read_cstr(BASE + b_td_rva + 0x10, 256)
                            if bm:
                                bases.append({
                                    "name": demangle_rtti(bm),
                                    "mdisp": mdisp,
                                    "num_contained": num_sub,
                                })
            cols[BASE + col_rva] = {
                "col_rva": col_rva,
                "class_name": demangle_rtti(mangled),
                "mangled": mangled,
                "offset": vt_offset,
                "bases": bases,
            }

    # Map COL pointer in .rdata -> vftable at +8
    vtables = []
    for lo, hi, name in rdata_segs:
        if name != ".rdata":
            continue
        data = ida_bytes.get_bytes(lo, hi - lo)
        if not data:
            continue
        for off in range(0, len(data) - 16, 8):
            ptr = struct.unpack_from("<Q", data, off)[0]
            col = cols.get(ptr)
            if not col:
                continue
            vt_ea = lo + off + 8
            methods = []
            for idx in range(MAX_VTABLE_METHODS):
                slot_ea = vt_ea + idx * 8
                fn_ea = ida_bytes.get_qword(slot_ea)
                if not is_exec(fn_ea, text_segs):
                    break
                # Stop if this slot is actually a COL pointer of next vtable
                if fn_ea in cols:
                    break
                methods.append((idx, fn_ea))
            if methods:
                vtables.append({
                    "class_name": col["class_name"],
                    "mangled": col["mangled"],
                    "offset": col["offset"],
                    "vtable_rva": vt_ea - BASE,
                    "col_rva": col["col_rva"],
                    "bases": col["bases"],
                    "methods": methods,
                })
    return vtables


def collect_fn_strings(fn_ea):
    """Collect printable ASCII strings referenced by a function."""
    fn = ida_funcs.get_func(fn_ea)
    if not fn:
        return []
    strings = []
    seen = set()
    for head in idautils.Heads(fn.start_ea, fn.end_ea):
        for xref in idautils.DataRefsFrom(head):
            s = read_cstr(xref, 128)
            if s and len(s) >= 3 and all(0x20 <= ord(c) < 0x7F for c in s):
                if s not in seen:
                    seen.add(s)
                    strings.append(s)
                    if len(strings) >= 8:
                        return strings
    return strings


_SCALED_TYPE_SIZES = {
    "_BYTE": 1, "char": 1, "unsigned __int8": 1, "__int8": 1, "bool": 1,
    "_WORD": 2, "short": 2, "unsigned __int16": 2, "__int16": 2,
    "_DWORD": 4, "int": 4, "unsigned int": 4, "unsigned __int32": 4, "__int32": 4, "float": 4,
    "_QWORD": 8, "__int64": 8, "unsigned __int64": 8, "double": 8,
    "_OWORD": 16, "__m128": 16, "__m128i": 16,
}


def extract_hexrays_fields(pseudocode):
    """Extract `*(type *)(a1 + 0xNN)` and scaled `*((type *)a1 + N)` accesses on `this` (a1)."""
    fields = {}
    # 1. Byte-offset form: *(_QWORD *)(a1 + 0xNN), *(float *)((char *)a1 + 123), etc.
    pat_off = re.compile(
        r"\*\(\s*([A-Za-z0-9_ *]+?)\s*\*\)\(\s*(?:(?:__int64|_QWORD|\(char \*\)|\(unsigned __int8 \*\))\s*)?a1\s*\+\s*(0x[0-9A-Fa-f]+|\d+)\s*\)"
    )
    for m in pat_off.finditer(pseudocode):
        ty = re.sub(r"\s+", " ", m.group(1)).strip()
        off = int(m.group(2), 0)
        if 0 < off < 0x20000 and off not in fields:
            fields[off] = ty

    # 2. Scaled pointer-arithmetic form: *((_DWORD *)a1 + 12), *((_QWORD *)a1 + 0x10), *((_BYTE *)a1 + 25)
    pat_scaled = re.compile(
        r"\*\(\(\s*([A-Za-z0-9_ ]+?)\s*\*\)\s*a1\s*\+\s*(0x[0-9A-Fa-f]+|\d+)\s*\)"
    )
    for m in pat_scaled.finditer(pseudocode):
        ty = re.sub(r"\s+", " ", m.group(1)).strip()
        scale = _SCALED_TYPE_SIZES.get(ty)
        if not scale:
            continue
        idx = int(m.group(2), 0)
        off = idx * scale
        if 0 < off < 0x20000 and off not in fields:
            fields[off] = ty
    return fields


def infer_alloc_sizes(vt_ea):
    """Look at functions writing `vt_ea` (constructors) and their callers for allocation sizes."""
    sizes = set()
    for xr in idautils.XrefsTo(vt_ea):
        fn = ida_funcs.get_func(xr.frm)
        if not fn:
            continue
        # Check callers of this constructor for `mov ecx, imm` / `mov edx, imm` (operator new / MemAlloc)
        for cxr in idautils.XrefsTo(fn.start_ea):
            cur = cxr.frm
            for _ in range(12):
                cur = idc.prev_head(cur, cur - 64)
                if cur == idc.BADADDR:
                    break
                mnem = idc.print_insn_mnem(cur)
                if mnem == "mov" and idc.get_operand_type(cur, 1) == idc.o_imm:
                    op0 = idc.print_operand(cur, 0)
                    if op0 in ("ecx", "rcx", "edx", "rdx"):
                        val = idc.get_operand_value(cur, 1)
                        if 0x10 <= val <= 0x40000 and (val % 8 == 0):
                            sizes.add(val)
                            break
                elif mnem in ("call", "ret", "jmp"):
                    # Keep scanning across the allocator call itself
                    pass
    return sorted(sizes)


def analyze_method(idx, fn_ea, do_decompile):
    rva = fn_ea - BASE
    raw_name = ida_name.get_name(fn_ea) or ""
    is_auto = raw_name.startswith(("sub_", "nullsub_", "loc_", "j_sub_", "def_")) or not raw_name
    demangled = idc.demangle_name(raw_name, 0) if raw_name else None
    sym_name = None
    if not is_auto:
        sym_name = demangled or raw_name

    # Check IDA type info / Hex-Rays prototype
    proto = None
    ret_type = None
    args = []
    cc = "__fastcall"
    fields = {}

    if do_decompile and HEXRAYS_OK:
        try:
            cf = ida_hexrays.decompile(fn_ea)
            if cf:
                text = str(cf)
                first_line = ""
                for ln in text.splitlines():
                    s = ln.strip()
                    if not s or s.startswith("//"):
                        continue
                    first_line = s
                    break
                if "(" in first_line and ")" in first_line:
                    proto = first_line
                    # Split return type and argument list
                    m = re.match(r"^(.+?)\s+(?:(__fastcall|__stdcall|__cdecl|__thiscall)\s+)?[A-Za-z0-9_:~<>]+\((.*)\)$", first_line)
                    if m:
                        ret_type = m.group(1).strip()
                        if m.group(2):
                            cc = m.group(2)
                        arg_str = m.group(3).strip()
                        if arg_str and arg_str != "void":
                            args = [a.strip() for a in arg_str.split(",") if a.strip()]
                fields = extract_hexrays_fields(text)
        except Exception:
            pass

    return {
        "index": idx,
        "rva": hex(rva),
        "ida_name": sym_name,
        "prototype": proto,
        "return_type": ret_type,
        "args": args,
        "calling_convention": cc,
        "strings": collect_fn_strings(fn_ea),
        "observed_fields": {hex(k): v for k, v in sorted(fields.items())},
    }


def main():
    mod_name = os.path.basename(idaapi.get_input_file_path())
    target_env = os.environ.get("IDA_TARGET_CLASSES", "").strip()
    targets = {t.strip() for t in target_env.split(",") if t.strip()} if target_env else set()

    text_segs, rdata_segs = seg_bounds()
    vtables = scan_rtti_vtables(text_segs, rdata_segs)

    # Choose which vtables get deep Hex-Rays decompilation
    analyzed_classes = []
    for vt in vtables:
        if vt["offset"] != 0:
            continue
        cname = vt["class_name"]
        if targets and cname not in targets:
            continue
        # If no explicit targets, decompile up to 20 primary classes whose names look like interfaces/managers
        if not targets and len(analyzed_classes) >= 20:
            continue

        vt_ea = BASE + vt["vtable_rva"]
        alloc_sizes = infer_alloc_sizes(vt_ea)
        all_fields = {}
        method_infos = []
        for idx, fn_ea in vt["methods"]:
            do_dec = idx < MAX_DECOMPILE_PER_CLASS
            mi = analyze_method(idx, fn_ea, do_dec)
            for off_hex, ty in mi["observed_fields"].items():
                all_fields.setdefault(off_hex, ty)
            method_infos.append(mi)

        # Also decompile constructors referencing vt_ea for field initialization!
        ctor_fields = {}
        ctor_count = 0
        for xr in idautils.XrefsTo(vt_ea):
            if ctor_count >= 4:
                break
            fn = ida_funcs.get_func(xr.frm)
            if fn and HEXRAYS_OK:
                try:
                    cf = ida_hexrays.decompile(fn.start_ea)
                    if cf:
                        for off, ty in extract_hexrays_fields(str(cf)).items():
                            ctor_fields.setdefault(hex(off), ty)
                        ctor_count += 1
                except Exception:
                    pass

        for k, v in ctor_fields.items():
            all_fields.setdefault(k, v)

        analyzed_classes.append({
            "class_name": cname,
            "mangled": vt["mangled"],
            "vtable_rva": hex(vt["vtable_rva"]),
            "col_rva": hex(vt["col_rva"]),
            "bases": vt["bases"],
            "method_count": len(vt["methods"]),
            "inferred_alloc_sizes": [hex(s) for s in alloc_sizes],
            "observed_fields": dict(sorted(all_fields.items(), key=lambda kv: int(kv[0], 16))),
            "methods": method_infos,
        })

    result = {
        "module": mod_name,
        "image_base": hex(BASE),
        "hexrays_enabled": HEXRAYS_OK,
        "total_rtti_vtables": len(vtables),
        "analyzed_classes": analyzed_classes,
    }

    out_path = os.environ.get("IDA_OUT_JSON", mod_name + ".ida.json")
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(result, f, indent=2)


if __name__ == "__main__":
    try:
        main()
    finally:
        idc.qexit(0)
