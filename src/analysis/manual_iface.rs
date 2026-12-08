//! Auto-discovery of vtable-only classes reached via `p*` patterns.
//!
//! For every pattern hit named `p*` that resolves to a data RVA, treat the
//! resolved address as a class singleton, read its vtable pointer, RTTI-walk
//! to recover the class name, and walk the vtable to count methods. Emit as
//! an `IfaceClass` alongside the registered-interface classes so the renderer
//! treats them uniformly.
//!
//! This is what makes things like `ifc::EnginePVSManager()` work without any
//! hardcoded entry — same mechanism `CreateInterface`-registered interfaces
//! use, just driven by pattern resolution instead of factory enumeration.

use memflow::prelude::v1::*;

use crate::analysis::rtti;
use crate::patterns::PatternReport;

/// A single vtable method slot on a discovered interface class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    pub index: usize,
    pub name: Option<String>,
}

/// An interface or pattern-discovered singleton class with its vtable slots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfaceClass {
    pub module: String,
    pub iface_name: String,
    pub rtti_class: Option<String>,
    pub methods: Vec<Method>,
    /// True when discovered via a `p*` pattern singleton rather than `CreateInterface`.
    pub manual: bool,
}

/// Maximum vtable slots we attempt to walk before bailing.
const MAX_METHODS: usize = 256;

pub fn discover<P: Process + MemoryView>(
    process: &mut P,
    report: &PatternReport,
) -> Vec<IfaceClass> {
    let modules: Vec<(String, u64, u64)> = process
        .module_list()
        .unwrap_or_default()
        .into_iter()
        .map(|m| (m.name.to_string(), m.base.to_umem(), m.size))
        .collect();

    let mut out = Vec::new();
    for hit in &report.hits {
        if !hit.found {
            continue;
        }
        if !hit.name.starts_with('p') {
            continue;
        }
        let Some(rva) = hit.rva else { continue };

        let Some((_, base, _)) = modules.iter().find(|(n, _, _)| n == &hit.module) else {
            continue;
        };
        let singleton_va = base + rva;

        // Read qword at the singleton — should be the vtable VA for class singletons.
        let Ok(vt_va) = process.read::<u64>(Address::from(singleton_va)).data_part() else {
            continue;
        };
        if vt_va < 0x10000 {
            continue;
        }

        // Locate which module hosts the vtable.
        let Some((_, vt_mod_base, vt_mod_size)) = modules
            .iter()
            .find(|(_, b, s)| vt_va >= *b && vt_va < b + s)
        else {
            continue;
        };

        // RTTI walk recovers the class name when the vtable carries a valid COL.
        // Non-class data (e.g. plain globals) silently fails this check.
        let Some(class_name) = rtti::resolve_class_name(process, vt_va, *vt_mod_base, *vt_mod_size)
        else {
            continue;
        };

        // Walk the vtable counting code-pointer slots until we hit non-code.
        let methods = walk_vtable_methods(process, vt_va, &modules);
        if methods == 0 {
            continue;
        }

        out.push(IfaceClass {
            module: hit.module.clone(),
            iface_name: hit.name.clone(),
            rtti_class: Some(class_name),
            methods: (0..methods)
                .map(|i| Method {
                    index: i,
                    name: None,
                })
                .collect(),
            manual: true,
        });
    }
    out
}

fn walk_vtable_methods<P: MemoryView>(
    process: &mut P,
    vt_va: u64,
    modules: &[(String, u64, u64)],
) -> usize {
    let Ok(raw) = process
        .read_raw(Address::from(vt_va), MAX_METHODS * 8)
        .data_part()
    else {
        return 0;
    };
    let mut count = 0;
    for chunk in raw.chunks_exact(8) {
        let p = u64::from_le_bytes(chunk.try_into().unwrap());
        if !modules.iter().any(|(_, b, s)| p >= *b && p < b + s) {
            break;
        }
        count += 1;
    }
    count
}
