//! Bundled vendor logger files embedded directly into the Rust binary and
//! emitted into `<out>/vendor/logger/` for every generated SDK.

/// Every file in `src/sdk/vendor/logger/` as `(relative_path_under_sdk, content, is_cpp_tu)`.
pub const VENDOR_LOGGER_FILES: &[(&str, &str, bool)] = &[
    ("vendor/logger/logger.h", include_str!("vendor/logger/logger.h"), false),
    ("vendor/logger/core/error.h", include_str!("vendor/logger/core/error.h"), false),
    ("vendor/logger/core/logger.h", include_str!("vendor/logger/core/logger.h"), false),
    ("vendor/logger/core/logger_impl.h", include_str!("vendor/logger/core/logger_impl.h"), false),
    ("vendor/logger/core/types.h", include_str!("vendor/logger/core/types.h"), false),
    ("vendor/logger/core/logger.cpp", include_str!("vendor/logger/core/logger.cpp"), true),
    ("vendor/logger/detail/platform.h", include_str!("vendor/logger/detail/platform.h"), false),
    ("vendor/logger/detail/utf8.h", include_str!("vendor/logger/detail/utf8.h"), false),
    ("vendor/logger/sinks/console_sink.h", include_str!("vendor/logger/sinks/console_sink.h"), false),
    ("vendor/logger/sinks/console_sink_impl.h", include_str!("vendor/logger/sinks/console_sink_impl.h"), false),
    ("vendor/logger/sinks/console_sink.cpp", include_str!("vendor/logger/sinks/console_sink.cpp"), true),
    ("vendor/logger/sinks/file_sink.h", include_str!("vendor/logger/sinks/file_sink.h"), false),
    ("vendor/logger/sinks/file_sink_impl.h", include_str!("vendor/logger/sinks/file_sink_impl.h"), false),
    ("vendor/logger/sinks/file_sink.cpp", include_str!("vendor/logger/sinks/file_sink.cpp"), true),
    ("vendor/logger/sinks/json_sink.h", include_str!("vendor/logger/sinks/json_sink.h"), false),
    ("vendor/logger/sinks/json_sink_impl.h", include_str!("vendor/logger/sinks/json_sink_impl.h"), false),
    ("vendor/logger/sinks/json_sink.cpp", include_str!("vendor/logger/sinks/json_sink.cpp"), true),
    ("vendor/logger/sinks/rotating_file.h", include_str!("vendor/logger/sinks/rotating_file.h"), false),
    ("vendor/logger/sinks/sink.h", include_str!("vendor/logger/sinks/sink.h"), false),
];
