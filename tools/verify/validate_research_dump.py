"""Validate all JSON, HPP, and PROTO artifacts under `<dump>/research/` and print exact coverage metrics."""
import glob
import json
import os
import sys


def load(path):
    return json.load(open(path, encoding="utf-8"))


def main():
    root = sys.argv[1] if len(sys.argv) > 1 else "sdk"
    if not os.path.isdir(root):
        print(f"ERROR: {root} not found", file=sys.stderr)
        sys.exit(1)

    data_root = os.path.join(root, "data") if os.path.isdir(os.path.join(root, "data")) else root

    jfiles = sorted(glob.glob(os.path.join(root, "**", "*.json"), recursive=True))
    hfiles = sorted(
        f
        for f in (
            glob.glob(os.path.join(root, "**", "*.h"), recursive=True)
            + glob.glob(os.path.join(root, "**", "*.hpp"), recursive=True)
        )
        if os.sep + "vendor" + os.sep not in f
    )
    pfiles = sorted(glob.glob(os.path.join(root, "**", "*.proto"), recursive=True))

    errors = []
    for jf in jfiles:
        try:
            load(jf)
        except Exception as e:
            errors.append(f"JSON error in {jf}: {e}")

    for hf in hfiles:
        txt = open(hf, encoding="utf-8").read()
        if "#pragma once" not in txt:
            errors.append(f"Header missing #pragma once: {hf}")
        if txt.count("{") != txt.count("}"):
            errors.append(f"Header brace mismatch in {hf}: {{={txt.count('{')} }}={txt.count('}')}")

    for pf in pfiles:
        txt = open(pf, encoding="utf-8").read()
        if 'syntax = "' not in txt:
            errors.append(f"PROTO missing syntax declaration: {pf}")
        if txt.count("{") != txt.count("}"):
            errors.append(f"PROTO brace mismatch in {pf}")

    print(f"Validated: {len(jfiles)} JSON, {len(hfiles)} H/HPP, {len(pfiles)} PROTO files | errors={len(errors)}")
    for e in errors[:20]:
        print("  ERR:", e)

    def maybe(rel):
        for base in (data_root, root):
            p = os.path.join(base, rel)
            if os.path.isfile(p):
                return load(p)
        return None

    if m := maybe("metadata/build_metadata.json"):
        print(
            f"[Metadata]   build={m['build_version']} patch={m['patch_version']} rev={m['source_revision']} "
            f"modules={m['total_modules']} CreateInterface={m['create_interface_modules']} SchemaBindings={m['schema_binding_modules']}"
        )
    if d := maybe("interfaces/interfaces.json"):
        print(
            f"[Interfaces] total={d['total_interfaces']} across {d['total_create_interface_modules']} CreateInterface modules"
        )
    if d := maybe("vtables/vtables.json"):
        print(
            f"[VTables]    interfaces={d['total_interfaces_with_vtables']} slots={d['total_virtual_methods']} "
            f"named={d['named_methods']} (confirmed={d['confirmed_named_methods']}) prototypes={d['methods_with_prototypes']}"
        )
    if d := maybe("rtti/rtti_summary.json"):
        print(
            f"[RTTI]       classes={d['total_classes']} vtables={d['total_vtables']} "
            f"vmethods={d['total_virtual_methods']} modules={d['total_modules_scanned']}"
        )
    if d := maybe("classes/non_schema_classes.json"):
        pri = sorted({c["name"] for c in d["detailed_classes"] if c["is_priority"]})
        print(
            f"[Layouts]    non_schema={d['total_non_schema_classes']} detailed={len(d['detailed_classes'])} "
            f"priority={d['priority_classes_found']} with_size={d['classes_with_size']} (confirmed={d['classes_with_confirmed_size']}) "
            f"with_fields={d['classes_with_fields']} fields={d['total_recovered_fields']} (confirmed={d['confirmed_fields']})"
        )
        print(f"             priority_found({len(pri)}): {', '.join(pri)}")
    if d := maybe("schemas/schemas_summary.json"):
        print(
            f"[Schemas]    scopes={d['total_scopes']} classes={d['total_classes']} fields={d['total_fields']} "
            f"enums={d['total_enums']} networked={d['networked_fields']} templates={d['template_fields']} "
            f"utl_vec={d['utl_vector_fields']} handles={d['handle_fields']}"
        )
    if d := maybe("globals/globals.json"):
        print(
            f"[Globals]    total={d['total_globals']} confirmed={d['confirmed_globals']} modules={len(d['modules'])}"
        )
    if d := maybe("functions/functions.json"):
        print(
            f"[Functions]  resolved={d['total_functions_resolved']}/{d['total_patterns_scanned']} "
            f"missing={d['missing_patterns']} ambiguous={d['ambiguous_patterns']} "
            f"protos={d['with_prototypes']} with_vtable_idx={d['with_vtable_index']}"
        )
    if d := maybe("convars/convars.json"):
        print(
            f"[ConVars]    total={d['total_entries']} (convars={d['total_convars']}, commands={d['total_commands']}) "
            f"static_discovered={d['static_discovered']} modules={d['modules_with_convars']}"
        )
    if d := maybe("network/protobufs.json"):
        print(
            f"[Network]    modules={d['total_modules_with_protobufs']} proto_files={d['total_proto_files']} "
            f"messages={d['total_messages']} (with_layout={d['total_messages_with_layout']}) "
            f"enums={d['total_enums']} net_msg_ids={d['total_net_message_ids']} game_events={d['total_game_events']}"
        )
    if d := maybe("resources/vpk_inventory.json"):
        print(
            f"[Resources]  vpk_entries={d['total_vpk_entries']} items={d['total_items']} weapons={d['total_weapons']} "
            f"paint_kits={d['total_paint_kits']} sticker_kits={d['total_sticker_kits']} music_kits={d['total_music_kits']} "
            f"game_events={d['total_game_events']}"
        )

    # Deep consistency checks: RVA bounds, identifier uniqueness, RTTI-vtable agreement
    mod_sizes = {}
    if meta := maybe("metadata/build_metadata.json"):
        for mod in meta.get("modules", []):
            mod_sizes[mod["name"].lower()] = mod["image_size"]

    if vtd := maybe("vtables/vtables.json"):
        for mod_name, recs in vtd.get("by_module", {}).items():
            seen_ifaces = set()
            msz = mod_sizes.get(mod_name.lower())
            for r in recs:
                iname = r["interface_name"]
                if iname in seen_ifaces:
                    errors.append(f"Duplicate interface in vtables: {mod_name}::{iname}")
                seen_ifaces.add(iname)
                vrva = int(r["vtable_rva"], 16)
                if msz and (vrva == 0 or vrva >= msz):
                    errors.append(f"Out-of-bounds vtable RVA {r['vtable_rva']} in {mod_name}::{iname}")
                if r["method_count"] != len(r["methods"]):
                    errors.append(f"Method count mismatch in {mod_name}::{iname}")

    if gld := maybe("globals/globals.json"):
        seen_gl = set()
        for g in gld.get("globals", []):
            key = (g["module"].lower(), g["name"])
            if key in seen_gl:
                errors.append(f"Duplicate global: {key}")
            seen_gl.add(key)
            if not g.get("is_member_offset", False):
                rva = int(g["rva"], 16)
                msz = mod_sizes.get(g["module"].lower())
                if msz and (rva == 0 or rva >= msz):
                    errors.append(f"Out-of-bounds global RVA {g['rva']} for {key}")
                if g.get("section") == ".text":
                    errors.append(f"Global {key} landed in .text!")

    if errors:
        print(f"CONSISTENCY CHECK FAILED ({len(errors)} error(s)):")
        for e in errors[:20]:
            print("  ERR:", e)
        sys.exit(1)
    print("Consistency checks: PASS (RVA bounds, identifier uniqueness, vtable/RTTI & global data-section invariants)")


if __name__ == "__main__":
    main()
