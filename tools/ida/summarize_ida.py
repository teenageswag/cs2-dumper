"""Summarize IDA Pro Hex-Rays JSON outputs and optionally generate versioned overrides TOML."""
import argparse, glob, json, os

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dir", help="tools/ida/out/<build>")
    ap.add_argument("--emit-overrides", help="Write overrides/<build>.toml from IDA outputs")
    args = ap.parse_args()

    total_classes = 0
    total_methods = 0
    total_protos = 0
    total_fields = 0

    build_tag = os.path.basename(os.path.normpath(args.dir))
    override_lines = [
        "# Auto-generated from reproducible headless IDA Pro 9.3 + Hex-Rays analysis.",
        "# Re-run: python tools/ida/run_ida_analysis.py && python tools/ida/summarize_ida.py tools/ida/out/<build> --emit-overrides overrides/<build>.toml",
        f'build_version = "{build_tag}"',
        f'description = "IDA Pro 9.3 Hex-Rays decompiled prototypes and field observations for CS2 build {build_tag}"',
        "",
    ]

    for p in sorted(glob.glob(os.path.join(args.dir, "*.json"))):
        base = os.path.basename(p)
        if base == "summary.json" or base.endswith("_probe.json"):
            continue
        d = json.load(open(p, encoding="utf-8"))
        mod = d.get("module", os.path.basename(p))
        print(f"=== {mod} (rtti_vtables={d.get('total_rtti_vtables')}, hexrays={d.get('hexrays_enabled')}) ===")
        for c in d.get("analyzed_classes", []):
            total_classes += 1
            mc = c.get("method_count", 0)
            protos = [m for m in c.get("methods", []) if m.get("prototype")]
            total_methods += mc
            total_protos += len(protos)
            fields = c.get("observed_fields", {})
            total_fields += len(fields)
            print(
                f"  {c['class_name']:32s} vt={c['vtable_rva']:10s} "
                f"methods={mc:3d} protos={len(protos):3d} "
                f"sizes={c.get('inferred_alloc_sizes', [])} fields={len(fields)}"
            )

            # Emit class layout override if we have observed fields or alloc sizes
            if args.emit_overrides and (fields or c.get("inferred_alloc_sizes")):
                override_lines.append("[[class_layouts]]")
                override_lines.append(f'module = "{mod}"')
                override_lines.append(f'class_name = "{c["class_name"]}"')
                sizes = c.get("inferred_alloc_sizes", [])
                if len(sizes) == 1:
                    override_lines.append(f"size = {int(sizes[0], 16)}")
                    override_lines.append('size_confidence = "inferred"')
                    override_lines.append('size_source = "decompile"')
                bases = [b["name"] for b in c.get("bases", []) if b["name"] != c["class_name"]][:3]
                if bases:
                    b_toml = ", ".join(f'"{b}"' for b in bases)
                    override_lines.append(f"base_classes = [{b_toml}]")
                override_lines.append(f'note = "Hex-Rays decompilation on vtable {c["vtable_rva"]} ({mc} methods)"')
                for off_hex, ty in sorted(fields.items(), key=lambda kv: int(kv[0], 16)):
                    off_int = int(off_hex, 16)
                    override_lines.append("")
                    override_lines.append("[[class_layouts.fields]]")
                    override_lines.append(f'name = "field_{off_hex}"')
                    override_lines.append(f'ty = "{ty}"')
                    override_lines.append(f"offset = {off_int}")
                    override_lines.append('confidence = "inferred"')
                    override_lines.append('source = "decompile"')
                override_lines.append("")

            # Emit interface method overrides for methods with Hex-Rays prototypes / verified IDA names
            if args.emit_overrides:
                for m in c.get("methods", []):
                    proto = (m.get("prototype") or "").strip()
                    if not proto or proto.startswith("//"):
                        continue
                    raw_sym = m.get("ida_name") or ""
                    # Filter out MSVC ICF / CRT FLIRT false positives
                    bad_sym = (
                        not raw_sym
                        or "_guard_check" in raw_sym
                        or raw_sym.startswith(("byte_", "word_", "dword_", "qword_", "sub_", "nullsub", "j_"))
                        or "Concurrency::" in raw_sym
                        or "_DeleteExceptionPtr" in raw_sym
                        or raw_sym.startswith("std::")
                    )
                    name = "unknown" if bad_sym else raw_sym
                    conf = "confirmed" if not bad_sym else "inferred"
                    override_lines.append("[[interface_methods]]")
                    override_lines.append(f'module = "{mod}"')
                    override_lines.append(f'target = "{c["class_name"]}"')
                    override_lines.append(f'index = {m["index"]}')
                    override_lines.append(f'rva = "{m["rva"]}"')
                    override_lines.append(f'name = "{name}"')
                    if m.get("prototype"):
                        esc = m["prototype"].replace("\\", "\\\\").replace('"', '\\"')
                        override_lines.append(f'prototype = "{esc}"')
                    if m.get("return_type"):
                        esc_r = m["return_type"].replace("\\", "\\\\").replace('"', '\\"')
                        override_lines.append(f'return_type = "{esc_r}"')
                    if m.get("args"):
                        a_toml = ", ".join('"' + a.replace("\\", "\\\\").replace('"', '\\"') + '"' for a in m["args"])
                        override_lines.append(f"args = [{a_toml}]")
                    override_lines.append(f'calling_convention = "{m.get("calling_convention", "__fastcall")}"')
                    override_lines.append(f'confidence = "{conf}"')
                    override_lines.append('source = "decompile"')
                    override_lines.append("")

    print(f"\nTotals: classes={total_classes}, methods={total_methods}, hexrays_protos={total_protos}, observed_fields={total_fields}")
    if args.emit_overrides:
        os.makedirs(os.path.dirname(os.path.abspath(args.emit_overrides)), exist_ok=True)
        with open(args.emit_overrides, "w", encoding="utf-8") as f:
            f.write("\n".join(override_lines))
        print(f"Wrote {args.emit_overrides}")

if __name__ == "__main__":
    main()
