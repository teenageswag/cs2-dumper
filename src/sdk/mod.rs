//! Direct C++ SDK generator built from in-memory schema, pattern, and interface models.

pub mod builder;
pub mod convars_emit;
pub mod core_emit;
pub mod emitter;
pub mod functions_emit;
pub mod interfaces_emit;
pub mod methods;
pub mod model;
pub mod naming;
pub mod schema_emit;
pub mod structs_emit;
pub mod type_parser;
pub mod vendor_logger;

pub use builder::build_model;
pub use emitter::{
    EmittedFiles, ExtraIncludes, STATIC_README_MD, STATIC_RUNTIME_HPP, layout_mode_error,
    render_sdk, write_sdk,
};
pub use methods::{MethodSpec, MethodsConfig};
pub use model::{BuildReport, Class, Enum, Field, Method, Module, SdkModel};
pub use naming::{NameOverrides, NamesLock};
pub use type_parser::{TypeExpr, parse_type};
