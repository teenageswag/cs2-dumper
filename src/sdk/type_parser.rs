//! Recursive parser for Source 2 schema type strings into a structured [`TypeExpr`] AST.
//!
//! Never panics on malformed or unknown input — any unrecognized syntax is
//! preserved as [`TypeExpr::Unresolved`] and emitted as
//! `std::uintptr_t /* unresolved: <type> */`.

/// Parsed representation of a Source 2 schema field type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeExpr {
    /// Mapped C++ primitive type (e.g. `"std::int32_t"`, `"float"`, `"bool"`).
    Primitive(&'static str),
    /// Named user/engine type (e.g. `"C_BaseEntity"`, `"Vector"`, `"A::B"`).
    Named(String),
    /// Integer non-type template argument (e.g. `64` in `CBitVec<64>`).
    IntLiteral(i64),
    /// Pointer indirection `T*`.
    Pointer(Box<TypeExpr>),
    /// Fixed-size array `T[N]`.
    Array { elem: Box<TypeExpr>, len: usize },
    /// Parameterized template `Name<A, B, ...>` with arbitrary nesting.
    Template { name: String, args: Vec<TypeExpr> },
    /// Unrecognized or non-addressable type (e.g. `bitfield:4`, syntax error).
    Unresolved(String),
}

/// Map a Source 2 primitive type name to its standard C++ equivalent.
pub fn map_primitive(name: &str) -> Option<&'static str> {
    match name {
        "bool" => Some("bool"),
        "char" => Some("char"),
        "int8" | "int8_t" | "signed char" => Some("std::int8_t"),
        "uint8" | "uint8_t" | "byte" | "unsigned char" => Some("std::uint8_t"),
        "int16" | "int16_t" | "short" | "signed short" => Some("std::int16_t"),
        "uint16" | "uint16_t" | "unsigned short" => Some("std::uint16_t"),
        "int32" | "int32_t" | "int" | "signed int" | "signed" => Some("std::int32_t"),
        "uint32" | "uint32_t" | "unsigned int" | "unsigned" => Some("std::uint32_t"),
        "int64" | "int64_t" | "long long" | "signed long long" | "__int64" => Some("std::int64_t"),
        "uint64" | "uint64_t" | "unsigned long long" | "unsigned __int64" => Some("std::uint64_t"),
        "float32" | "float" => Some("float"),
        "float64" | "double" => Some("double"),
        "void" => Some("void"),
        "intp" | "intptr_t" => Some("std::intptr_t"),
        "uintp" | "uintptr_t" => Some("std::uintptr_t"),
        "size_t" => Some("std::size_t"),
        _ => None,
    }
}

/// Built-in non-template engine/math/string types declared in `runtime.hpp` under `namespace sdk`.
pub fn is_runtime_type(name: &str) -> bool {
    matches!(
        name,
        "Vector"
            | "Vector2D"
            | "Vector4D"
            | "VectorWS"
            | "VectorAligned"
            | "QAngle"
            | "Quaternion"
            | "QuaternionStorage"
            | "RadianEuler"
            | "DegreeEuler"
            | "RotationVector"
            | "Color"
            | "matrix3x4_t"
            | "matrix3x4a_t"
            | "CTransform"
            | "CTransformWS"
            | "fltx4"
            | "AABB_t"
            | "GameTime_t"
            | "GameTick_t"
            | "CEntityHandle"
            | "CEntityIndex"
            | "CPlayerSlot"
            | "CSplitScreenSlot"
            | "CGlobalSymbol"
            | "CGlobalSymbolCaseSensitive"
            | "CUtlString"
            | "CUtlStringToken"
            | "CUtlStringTokenWithStorage"
            | "CUtlSymbol"
            | "CUtlSymbolLarge"
            | "CUtlBinaryBlock"
            | "CBufferString"
            | "CResourceString"
            | "CEntityNameString"
            | "CNetworkVarChainer"
            | "CNetworkedQuantizedFloat"
            | "KeyValues"
            | "KeyValues3"
            | "HSCRIPT"
            | "CStrongHandleVoid"
            | "PulseSymbol_t"
            | "WorldGroupId_t"
            | "ChangeAccessorFieldPathIndex_t"
    )
}

/// Built-in template types declared in `runtime.hpp` under `namespace sdk`,
/// or standard library templates (`std::pair`, `std::unique_ptr`).
pub fn is_runtime_template(name: &str) -> bool {
    matches!(
        name,
        "CHandle"
            | "CStrongHandle"
            | "CStrongHandleCopyable"
            | "CWeakHandle"
            | "CResourceNameTyped"
            | "CUtlVector"
            | "CUtlLeanVector"
            | "CUtlVectorFixedGrowable"
            | "CUtlLeanVectorFixedGrowable"
            | "CUtlVectorEmbeddedNetworkVar"
            | "C_UtlVectorEmbeddedNetworkVar"
            | "CNetworkUtlVectorBase"
            | "C_NetworkUtlVectorBase"
            | "CUtlHashtable"
            | "CUtlOrderedMap"
            | "CSmartPtr"
            | "CRelativeArray"
            | "CResourcePointer"
            | "CResourceArray"
            | "CAnimNetVar"
            | "CAnimValue"
            | "CAnimScriptParam"
            | "CVariantBase"
            | "CEntityOutputTemplate"
            | "CBitVec"
            | "CTypedBitVec"
            | "std::pair"
            | "std::unique_ptr"
    )
}

/// Sanitize a Source 2 scoped name (e.g. `CPulseCell_Timeline::TimelineEvent_t`)
/// into a valid flat C++ identifier (`CPulseCell_Timeline_TimelineEvent_t`).
pub fn sanitize_cpp_ident(raw: &str) -> String {
    let replaced = raw.replace("::", "_");
    let mut out = String::with_capacity(replaced.len());
    for c in replaced.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        return "_unnamed".to_string();
    }
    if out.as_bytes()[0].is_ascii_digit() {
        out.insert(0, '_');
    }
    if is_cpp_keyword(&out) {
        out.push('_');
    }
    out
}

pub fn is_cpp_keyword(s: &str) -> bool {
    matches!(
        s,
        "alignas"
            | "alignof"
            | "and"
            | "and_eq"
            | "asm"
            | "auto"
            | "bitand"
            | "bitor"
            | "bool"
            | "break"
            | "case"
            | "catch"
            | "char"
            | "char8_t"
            | "char16_t"
            | "char32_t"
            | "class"
            | "compl"
            | "concept"
            | "const"
            | "consteval"
            | "constexpr"
            | "constinit"
            | "const_cast"
            | "continue"
            | "co_await"
            | "co_return"
            | "co_yield"
            | "decltype"
            | "default"
            | "delete"
            | "do"
            | "double"
            | "dynamic_cast"
            | "else"
            | "enum"
            | "explicit"
            | "export"
            | "extern"
            | "false"
            | "float"
            | "for"
            | "friend"
            | "goto"
            | "if"
            | "inline"
            | "int"
            | "long"
            | "mutable"
            | "namespace"
            | "new"
            | "noexcept"
            | "not"
            | "not_eq"
            | "nullptr"
            | "operator"
            | "or"
            | "or_eq"
            | "private"
            | "protected"
            | "public"
            | "register"
            | "reinterpret_cast"
            | "requires"
            | "return"
            | "short"
            | "signed"
            | "sizeof"
            | "static"
            | "static_assert"
            | "static_cast"
            | "struct"
            | "switch"
            | "template"
            | "this"
            | "thread_local"
            | "throw"
            | "true"
            | "try"
            | "typedef"
            | "typeid"
            | "typename"
            | "union"
            | "unsigned"
            | "using"
            | "virtual"
            | "void"
            | "volatile"
            | "wchar_t"
            | "while"
            | "xor"
            | "xor_eq"
    )
}

/// Sanitize text placed inside a `/* ... */` comment so it can never prematurely close it.
pub fn sanitize_comment(raw: &str) -> String {
    raw.replace("*/", "* /")
        .replace('\n', " ")
        .replace('\r', "")
}

/// Parse a Source 2 schema type string into a [`TypeExpr`] tree.
///
/// Guarantees: never panics; any unparseable input yields `TypeExpr::Unresolved`.
pub fn parse_type(raw: &str) -> TypeExpr {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return TypeExpr::Unresolved(String::new());
    }
    if trimmed.starts_with("bitfield:") {
        return TypeExpr::Unresolved(trimmed.to_string());
    }

    let mut parser = Parser::new(trimmed);
    match parser.parse_type() {
        Some(expr) => {
            parser.skip_ws();
            if parser.is_eof() {
                expr
            } else {
                TypeExpr::Unresolved(trimmed.to_string())
            }
        }
        None => TypeExpr::Unresolved(trimmed.to_string()),
    }
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn starts_with(&self, s: &str) -> bool {
        self.src[self.pos..].starts_with(s)
    }

    fn consume_word(&mut self, word: &str) -> bool {
        self.skip_ws();
        if !self.starts_with(word) {
            return false;
        }
        let next_pos = self.pos + word.len();
        if let Some(&b) = self.bytes.get(next_pos)
            && (b.is_ascii_alphanumeric() || b == b'_')
        {
            return false;
        }
        self.pos = next_pos;
        true
    }

    fn parse_ident(&mut self) -> Option<&'a str> {
        self.skip_ws();
        let start = self.pos;
        let first = self.peek()?;
        if !(first.is_ascii_alphabetic() || first == b'_') {
            return None;
        }
        self.pos += 1;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        Some(&self.src[start..self.pos])
    }

    fn parse_qualified_name(&mut self) -> Option<String> {
        self.skip_ws();
        // Strip leading cv-qualifiers and `struct`/`class`/`enum` keywords if present.
        while self.consume_word("const")
            || self.consume_word("volatile")
            || self.consume_word("struct")
            || self.consume_word("class")
            || self.consume_word("enum")
        {}

        // Check multi-word C primitives like `unsigned int`, `long long`, etc.
        let save = self.pos;
        if let Some(first) = self.parse_ident() {
            if matches!(first, "unsigned" | "signed" | "long") {
                let mut words = vec![first];
                loop {
                    let word_save = self.pos;
                    if let Some(next) = self.parse_ident()
                        && matches!(
                            next,
                            "char"
                                | "short"
                                | "int"
                                | "long"
                                | "__int8"
                                | "__int16"
                                | "__int32"
                                | "__int64"
                        )
                    {
                        words.push(next);
                    } else {
                        self.pos = word_save;
                        break;
                    }
                }
                let joined = words.join(" ");
                if map_primitive(&joined).is_some() {
                    return Some(joined);
                }
                // Rewind if it wasn't a multi-word primitive.
                self.pos = save;
            } else {
                self.pos = save;
            }
        }

        // Optional leading `::`
        self.skip_ws();
        if self.starts_with("::") {
            self.pos += 2;
        }

        let mut name = String::from(self.parse_ident()?);
        loop {
            let save_sep = self.pos;
            self.skip_ws();
            if self.starts_with("::") {
                self.pos += 2;
                if let Some(seg) = self.parse_ident() {
                    name.push_str("::");
                    name.push_str(seg);
                } else {
                    self.pos = save_sep;
                    break;
                }
            } else {
                self.pos = save_sep;
                break;
            }
        }
        Some(name)
    }

    fn parse_int_literal(&mut self) -> Option<i64> {
        self.skip_ws();
        let save = self.pos;
        let negative = if self.peek() == Some(b'-') {
            self.pos += 1;
            true
        } else {
            false
        };
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            self.pos = save;
            return None;
        }
        let digits = &self.src[start..self.pos];
        let val = digits.parse::<i64>().ok()?;
        Some(if negative { -val } else { val })
    }

    fn parse_type(&mut self) -> Option<TypeExpr> {
        self.skip_ws();
        let name = self.parse_qualified_name()?;

        // Check for template arguments `<...>`
        self.skip_ws();
        let mut expr = if self.peek() == Some(b'<') {
            self.pos += 1;
            let mut args = Vec::new();
            self.skip_ws();
            if self.peek() == Some(b'>') {
                self.pos += 1;
            } else {
                loop {
                    let arg = self.parse_template_arg()?;
                    args.push(arg);
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => {
                            self.pos += 1;
                        }
                        Some(b'>') => {
                            self.pos += 1;
                            break;
                        }
                        _ => return None,
                    }
                }
            }
            TypeExpr::Template { name, args }
        } else if let Some(prim) = map_primitive(&name) {
            TypeExpr::Primitive(prim)
        } else {
            TypeExpr::Named(name)
        };

        // Parse trailing qualifiers, pointers `*`, and array dimensions `[N]`.
        // Collect array dimensions in order so `int32[3][4]` nests as
        // Array(Array(int32, 4), 3) — matching C++ `std::array<std::array<int32_t, 4>, 3>`.
        loop {
            self.skip_ws();
            if self.consume_word("const") || self.consume_word("volatile") {
                continue;
            }
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    expr = TypeExpr::Pointer(Box::new(expr));
                }
                Some(b'[') => {
                    let mut dims = Vec::new();
                    while self.peek() == Some(b'[') {
                        self.pos += 1;
                        self.skip_ws();
                        let len_start = self.pos;
                        while let Some(b) = self.peek() {
                            if b.is_ascii_digit() {
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                        if self.pos == len_start {
                            return None;
                        }
                        let len = self.src[len_start..self.pos].parse::<usize>().ok()?;
                        self.skip_ws();
                        if self.peek() != Some(b']') {
                            return None;
                        }
                        self.pos += 1;
                        dims.push(len);
                        self.skip_ws();
                    }
                    for len in dims.into_iter().rev() {
                        expr = TypeExpr::Array {
                            elem: Box::new(expr),
                            len,
                        };
                    }
                }
                _ => break,
            }
        }

        Some(expr)
    }

    fn parse_template_arg(&mut self) -> Option<TypeExpr> {
        self.skip_ws();
        if let Some(n) = self.parse_int_literal() {
            return Some(TypeExpr::IntLiteral(n));
        }
        self.parse_type()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_primitives() {
        assert_eq!(parse_type("int32"), TypeExpr::Primitive("std::int32_t"));
        assert_eq!(parse_type("float32"), TypeExpr::Primitive("float"));
        assert_eq!(parse_type("float64"), TypeExpr::Primitive("double"));
        assert_eq!(parse_type("uint8"), TypeExpr::Primitive("std::uint8_t"));
        assert_eq!(parse_type("bool"), TypeExpr::Primitive("bool"));
        assert_eq!(
            parse_type("unsigned int"),
            TypeExpr::Primitive("std::uint32_t")
        );
        assert_eq!(
            parse_type("const char*"),
            TypeExpr::Pointer(Box::new(TypeExpr::Primitive("char")))
        );
    }

    #[test]
    fn parses_pointers_and_arrays() {
        assert_eq!(
            parse_type("C_BaseEntity*"),
            TypeExpr::Pointer(Box::new(TypeExpr::Named("C_BaseEntity".into())))
        );
        assert_eq!(
            parse_type("void**"),
            TypeExpr::Pointer(Box::new(TypeExpr::Pointer(Box::new(TypeExpr::Primitive(
                "void"
            )))))
        );
        assert_eq!(
            parse_type("int32[16]"),
            TypeExpr::Array {
                elem: Box::new(TypeExpr::Primitive("std::int32_t")),
                len: 16,
            }
        );
        assert_eq!(
            parse_type("int32[3][4]"),
            TypeExpr::Array {
                elem: Box::new(TypeExpr::Array {
                    elem: Box::new(TypeExpr::Primitive("std::int32_t")),
                    len: 4,
                }),
                len: 3,
            }
        );
    }

    #[test]
    fn parses_nested_templates_and_array_of_templates() {
        assert_eq!(
            parse_type("CNetworkUtlVectorBase<CHandle<C_BaseEntity>>"),
            TypeExpr::Template {
                name: "CNetworkUtlVectorBase".into(),
                args: vec![TypeExpr::Template {
                    name: "CHandle".into(),
                    args: vec![TypeExpr::Named("C_BaseEntity".into())],
                }],
            }
        );
        assert_eq!(
            parse_type("CUtlHashtable<CHandle<CFuncMover>, PathMoverEntitySpawn>"),
            TypeExpr::Template {
                name: "CUtlHashtable".into(),
                args: vec![
                    TypeExpr::Template {
                        name: "CHandle".into(),
                        args: vec![TypeExpr::Named("CFuncMover".into())],
                    },
                    TypeExpr::Named("PathMoverEntitySpawn".into()),
                ],
            }
        );
        assert_eq!(
            parse_type("CUtlLeanVectorFixedGrowable<CGlobalSymbol, 3>"),
            TypeExpr::Template {
                name: "CUtlLeanVectorFixedGrowable".into(),
                args: vec![
                    TypeExpr::Named("CGlobalSymbol".into()),
                    TypeExpr::IntLiteral(3),
                ],
            }
        );
        assert_eq!(
            parse_type("CHandle<C_BaseEntity>[64]"),
            TypeExpr::Array {
                elem: Box::new(TypeExpr::Template {
                    name: "CHandle".into(),
                    args: vec![TypeExpr::Named("C_BaseEntity".into())],
                }),
                len: 64,
            }
        );
    }

    #[test]
    fn handles_bitfield_and_malformed_without_panicking() {
        assert_eq!(
            parse_type("bitfield:4"),
            TypeExpr::Unresolved("bitfield:4".into())
        );
        assert_eq!(parse_type(""), TypeExpr::Unresolved(String::new()));
        assert_eq!(
            parse_type("CHandle<Broken"),
            TypeExpr::Unresolved("CHandle<Broken".into())
        );
        assert_eq!(
            parse_type("int32[abc]"),
            TypeExpr::Unresolved("int32[abc]".into())
        );
        assert_eq!(
            parse_type("foo bar baz"),
            TypeExpr::Unresolved("foo bar baz".into())
        );
    }
}
