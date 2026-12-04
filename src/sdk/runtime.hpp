// Static runtime header for cs2-sdk (built on macros_base.hpp).
// This file is copied verbatim into sdk/runtime.hpp — it is NOT generated.
//
// Provides:
//   - Source 2 engine math, handle, string, and container types (from macros_base.hpp)
//   - Pluggable sdk::SchemaManager with (module, class, field) cache and validate()
//   - SCHEMA_IN(module, class, field, name, ...) and SCHEMA(class, field, name, ...) macros
//   - sdk::find(), sdk::find_rel32() runtime IDA-pattern scanners
//   - sdk::vfunc<Ret>(this, idx, ...) virtual call helper

#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifdef min
#undef min
#endif
#ifdef max
#undef max
#endif

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <memory>
#include <string>
#include <string_view>
#include <unordered_map>
#include <utility>
#include <vector>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

// ============================================================================
// Source 2 Base Engine Types (derived from src/output/macros_base.hpp)
// ============================================================================

using int8 = std::int8_t;
using int16 = std::int16_t;
using int32 = std::int32_t;
using int64 = std::int64_t;
using uint8 = std::uint8_t;
using uint16 = std::uint16_t;
using uint32 = std::uint32_t;
using uint64 = std::uint64_t;
using float32 = float;
using float64 = double;

using GameTime_t = float;
using GameTick_t = std::int32_t;

using PulseSymbol_t = std::uint64_t;
using PulseDocNodeID_t = std::uint32_t;
using PulseRuntimeChunkIndex_t = std::int32_t;
using PulseRegisterMap_t = std::uint64_t;
using WorldGroupId_t = std::uint32_t;
using ChangeAccessorFieldPathIndex_t = std::int32_t;
using CStrongHandleVoid = std::uint64_t;
using HSCRIPT = void*;

// Entity handle resolvers (defined inline in impl/entity_system.hpp when included).
void* CS2_GetEntityByIndex(int index) noexcept;
void* CS2_GetEntityByHandle(std::uint32_t handle) noexcept;

// 32-bit entity handle: low 15 bits = entity index, high bits = serial number.
template <typename T>
struct CHandle {
    static constexpr std::uint32_t kInvalid = 0xFFFFFFFF;

    std::uint32_t m_Handle;

    std::uint32_t GetIndex() const noexcept { return m_Handle & 0x7FFF; }
    std::uint32_t GetSerial() const noexcept { return m_Handle >> 15; }
    bool IsValid() const noexcept { return m_Handle != kInvalid; }

    T* Get() const noexcept {
        return IsValid() ? static_cast<T*>(CS2_GetEntityByHandle(m_Handle)) : nullptr;
    }

    bool operator==(const CHandle& o) const noexcept { return m_Handle == o.m_Handle; }
    bool operator!=(const CHandle& o) const noexcept { return m_Handle != o.m_Handle; }
};
static_assert(sizeof(CHandle<int>) == 4, "CHandle must be 4 bytes");

struct CEntityHandle {
    std::uint32_t m_Handle;
    std::uint32_t GetIndex() const noexcept { return m_Handle & 0x7FFF; }
    std::uint32_t GetSerial() const noexcept { return m_Handle >> 15; }
    bool IsValid() const noexcept { return m_Handle != 0xFFFFFFFF; }
};
static_assert(sizeof(CEntityHandle) == 4, "CEntityHandle must be 4 bytes");

struct CEntityIndex {
    std::int32_t m_Value;
};

struct CPlayerSlot {
    std::int32_t m_Value;
};

struct CSplitScreenSlot {
    std::int32_t m_Value;
};

template <typename T>
using CStrongHandle = std::uint64_t;

template <typename T>
struct CStrongHandleCopyable {
    std::uint64_t m_hHandle;
};

template <typename T>
struct CWeakHandle {
    std::uint64_t m_hHandle;
};

template <typename T>
struct CResourceNameTyped {
    std::uint64_t m_nHashCode;
};

// Containers (compatible with forward-declared T)
template <typename T, typename A = void*>
struct CUtlVector {
    T* m_pElements;
    int m_Size;
    int m_Capacity;

    int count() const noexcept { return m_Size; }
    T* data() noexcept { return m_pElements; }
    const T* data() const noexcept { return m_pElements; }
    T& operator[](int i) noexcept { return m_pElements[i]; }
    const T& operator[](int i) const noexcept { return m_pElements[i]; }
};

template <typename T>
struct CUtlLeanVector {
    T* m_pElements;
    int m_Size;
};

template <typename T, int N>
struct CUtlVectorFixedGrowable {
    T m_Elements[N];
    int m_Size;
};

template <typename T, int N>
struct CUtlLeanVectorFixedGrowable {
    T m_Elements[N];
    int m_Size;
    int m_Capacity;
};

template <typename T, typename A = void*>
struct CUtlVectorEmbeddedNetworkVar {
    T* m_pElements;
    int m_Size;
    int m_Capacity;
};

template <typename T>
using C_UtlVectorEmbeddedNetworkVar = CUtlVectorEmbeddedNetworkVar<T>;

template <typename T, typename A = void*>
struct CNetworkUtlVectorBase {
    T* m_pElements;
    int m_Size;
};

template <typename T>
using C_NetworkUtlVectorBase = CNetworkUtlVectorBase<T>;

template <typename K, typename V, typename L = void*>
struct CUtlOrderedMap {
    std::uint8_t m_Data[64];
};

template <typename K, typename V = K, typename H = void*, typename E = void*>
struct CUtlHashtable {
    std::uint8_t m_Data[64];
};

template <typename T>
struct CAnimNetVar {
    T m_Value;
};

template <typename T>
struct CAnimValue {
    T m_Value;
};

template <typename T>
struct CAnimScriptParam {};

template <typename T>
struct CVariantBase {};

template <typename T>
struct CResourcePointer {};

template <typename T>
struct CResourceArray {};

template <typename T>
struct CEntityOutputTemplate {
    std::uint8_t m_Data[40];
};

template <typename T>
struct CSmartPtr {
    T* m_pData;
};

template <typename T>
struct CRelativeArray {
    std::int32_t m_nOffset;
    std::int32_t m_nCount;
};

template <int N>
struct CBitVec {
    std::uint32_t m_Data[(N + 31) / 32];
};

template <int N>
struct CTypedBitVec {
    std::uint32_t m_Data[(N + 31) / 32];
};

struct CNetworkVarChainer {
    std::uint8_t m_Data[64];
};

struct CNetworkedQuantizedFloat {
    float m_Value;
    std::uint16_t m_Encoder;
    bool m_Unregistered;
};

// Strings / symbols
struct CUtlString {
    const char* m_pString;
};

struct CUtlSymbolLarge {
    std::uint64_t m_Id;
};

struct CUtlSymbol {
    std::uint32_t m_Id;
};

struct CUtlStringToken {
    std::uint32_t m_nHashCode;
};

struct CUtlStringTokenWithStorage {
    std::uint64_t m_Id;
};

struct CUtlBinaryBlock {
    void* m_pData;
    int m_Size;
};

struct CBufferString {
    char m_buffer[256];
};

struct CResourceString {
    const char* m_pString;
};

struct CEntityNameString {
    const char* m_pString;
};

struct CGlobalSymbol {
    std::uint64_t m_Id;
};

struct CGlobalSymbolCaseSensitive {
    std::uint64_t m_Id;
};

struct KeyValues {
    void* m_pData;
};

struct KeyValues3 {
    void* m_pData;
};

// Math types
struct fltx4 {
    std::uint32_t v[4];
};

struct Vector {
    float x, y, z;
};

struct Vector2D {
    float x, y;
};

struct Vector4D {
    float x, y, z, w;
};

struct QAngle {
    float x, y, z;
};

struct Quaternion {
    float x, y, z, w;
};

struct RotationVector {
    float x, y, z;
};

struct RadianEuler {
    float x, y, z;
};

struct DegreeEuler {
    float x, y, z;
};

struct matrix3x4_t {
    float m[3][4];
};

struct matrix3x4a_t {
    float m[3][4];
};

struct Color {
    std::uint8_t r, g, b, a;
};

struct AABB_t {
    Vector m_vMinBounds;
    Vector m_vMaxBounds;
};

struct CTransform {
    Vector m_vPosition;
    Quaternion m_orientation;
};

using QuaternionStorage = Quaternion;
using VectorWS = Vector;
using VectorAligned = Vector;
using CTransformWS = CTransform;

// ============================================================================
// namespace sdk — Runtime Helpers, Pattern Scanner, Virtual Call, SchemaManager
// ============================================================================

namespace sdk {

// Re-export base types inside `namespace sdk` so generated headers can spell
// `sdk::Vector`, `sdk::CHandle<T>`, `sdk::CUtlVector<T>`, etc. unambiguously.
using ::AABB_t;
using ::CAnimNetVar;
using ::CAnimScriptParam;
using ::CAnimValue;
using ::CBitVec;
using ::CBufferString;
using ::CEntityHandle;
using ::CEntityIndex;
using ::CEntityNameString;
using ::CEntityOutputTemplate;
using ::CGlobalSymbol;
using ::CGlobalSymbolCaseSensitive;
using ::CHandle;
using ::CNetworkUtlVectorBase;
using ::CNetworkVarChainer;
using ::CNetworkedQuantizedFloat;
using ::CPlayerSlot;
using ::CRelativeArray;
using ::CResourceArray;
using ::CResourceNameTyped;
using ::CResourcePointer;
using ::CResourceString;
using ::CSmartPtr;
using ::CSplitScreenSlot;
using ::CStrongHandle;
using ::CStrongHandleCopyable;
using ::CStrongHandleVoid;
using ::CTransform;
using ::CTransformWS;
using ::CTypedBitVec;
using ::CUtlBinaryBlock;
using ::CUtlHashtable;
using ::CUtlLeanVector;
using ::CUtlLeanVectorFixedGrowable;
using ::CUtlOrderedMap;
using ::CUtlString;
using ::CUtlStringToken;
using ::CUtlStringTokenWithStorage;
using ::CUtlSymbol;
using ::CUtlSymbolLarge;
using ::CUtlVector;
using ::CUtlVectorEmbeddedNetworkVar;
using ::CUtlVectorFixedGrowable;
using ::CVariantBase;
using ::CWeakHandle;
using ::C_NetworkUtlVectorBase;
using ::C_UtlVectorEmbeddedNetworkVar;
using ::ChangeAccessorFieldPathIndex_t;
using ::Color;
using ::DegreeEuler;
using ::GameTick_t;
using ::GameTime_t;
using ::HSCRIPT;
using ::KeyValues;
using ::KeyValues3;
using ::PulseSymbol_t;
using ::QAngle;
using ::Quaternion;
using ::QuaternionStorage;
using ::RadianEuler;
using ::RotationVector;
using ::Vector;
using ::Vector2D;
using ::Vector4D;
using ::VectorAligned;
using ::VectorWS;
using ::WorldGroupId_t;
using ::fltx4;
using ::matrix3x4_t;
using ::matrix3x4a_t;

// ----------------------------------------------------------------------------
// Module base & CreateInterface helpers (runtime-resolved, update-resilient)
// ----------------------------------------------------------------------------

inline std::uintptr_t module_base(const char* module_name) noexcept {
#ifdef _WIN32
    if (!module_name) return 0;
    return reinterpret_cast<std::uintptr_t>(GetModuleHandleA(module_name));
#else
    (void)module_name;
    return 0;
#endif
}

template <typename T>
inline T* get_interface(const char* module_name, const char* interface_name) noexcept {
#ifdef _WIN32
    if (!module_name || !interface_name) return nullptr;
    HMODULE mod = GetModuleHandleA(module_name);
    if (!mod) return nullptr;
    using CreateInterfaceFn = void*(__cdecl*)(const char*, int*);
    auto create_iface = reinterpret_cast<CreateInterfaceFn>(
        GetProcAddress(mod, "CreateInterface")
    );
    if (!create_iface) return nullptr;
    return static_cast<T*>(create_iface(interface_name, nullptr));
#else
    (void)module_name;
    (void)interface_name;
    return nullptr;
#endif
}

// ----------------------------------------------------------------------------
// Virtual function call helper
// ----------------------------------------------------------------------------

template <typename Ret, typename... Args>
inline Ret vfunc(void* self, std::size_t index, Args&&... args) {
    using fn_t = Ret(__fastcall*)(void*, Args...);
    auto** vtable = *reinterpret_cast<void***>(self);
    auto fn = reinterpret_cast<fn_t>(vtable[index]);
    return fn(self, std::forward<Args>(args)...);
}

template <typename Ret, typename... Args>
inline Ret vfunc(const void* self, std::size_t index, Args&&... args) {
    using fn_t = Ret(__fastcall*)(const void*, Args...);
    auto* const* vtable = *reinterpret_cast<void* const* const*>(self);
    auto fn = reinterpret_cast<fn_t>(vtable[index]);
    return fn(self, std::forward<Args>(args)...);
}

// ----------------------------------------------------------------------------
// Runtime IDA-style pattern scanner
// ----------------------------------------------------------------------------

namespace detail {

inline bool parse_ida_pattern(const char* pattern, std::vector<std::uint8_t>& bytes, std::vector<std::uint8_t>& mask) {
    bytes.clear();
    mask.clear();
    if (!pattern) return false;
    const char* p = pattern;
    while (*p) {
        while (*p == ' ' || *p == '\t') ++p;
        if (!*p) break;
        if (*p == '?') {
            bytes.push_back(0);
            mask.push_back(0);
            ++p;
            if (*p == '?') ++p;
        } else {
            auto hex_val = [](char c) -> int {
                if (c >= '0' && c <= '9') return c - '0';
                if (c >= 'a' && c <= 'f') return c - 'a' + 10;
                if (c >= 'A' && c <= 'F') return c - 'A' + 10;
                return -1;
            };
            int hi = hex_val(p[0]);
            int lo = p[1] ? hex_val(p[1]) : -1;
            if (hi < 0 || lo < 0) return false;
            bytes.push_back(static_cast<std::uint8_t>((hi << 4) | lo));
            mask.push_back(1);
            p += 2;
        }
    }
    return !bytes.empty();
}

} // namespace detail

inline void* find(const char* module_name, const char* ida_pattern) noexcept {
#ifdef _WIN32
    if (!module_name || !ida_pattern) return nullptr;
    HMODULE mod = GetModuleHandleA(module_name);
    if (!mod) return nullptr;

    auto* base = reinterpret_cast<const std::uint8_t*>(mod);
    auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return nullptr;
    auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) return nullptr;

    std::vector<std::uint8_t> bytes;
    std::vector<std::uint8_t> mask;
    if (!detail::parse_ida_pattern(ida_pattern, bytes, mask)) return nullptr;

    const std::size_t img_size = nt->OptionalHeader.SizeOfImage;
    const std::size_t need = bytes.size();
    if (img_size < need) return nullptr;

    for (std::size_t i = 0; i <= img_size - need; ++i) {
        bool matched = true;
        for (std::size_t j = 0; j < need; ++j) {
            if (mask[j] && base[i + j] != bytes[j]) {
                matched = false;
                break;
            }
        }
        if (matched) {
            return const_cast<std::uint8_t*>(base + i);
        }
    }
#else
    (void)module_name;
    (void)ida_pattern;
#endif
    return nullptr;
}

inline void* find_rel32(
    const char* module_name,
    const char* ida_pattern,
    std::size_t rel_off,
    std::int64_t extra_off = 0
) noexcept {
    auto* match = reinterpret_cast<std::uint8_t*>(find(module_name, ida_pattern));
    if (!match) return nullptr;
    std::int32_t disp = 0;
    std::memcpy(&disp, match + rel_off, sizeof(disp));
    return match + rel_off + 4 + disp + extra_off;
}

// ----------------------------------------------------------------------------
// Pluggable SchemaManager (keyed by (module, class, field) + validate())
//
// Define SDK_CUSTOM_SCHEMA_MANAGER before including runtime.hpp to supply your
// own sdk::SchemaManager class, OR call sdk::SchemaManager::set_provider(...)
// at startup to plug in a custom offset lookup callback.
// ----------------------------------------------------------------------------

#ifndef SDK_CUSTOM_SCHEMA_MANAGER

class SchemaManager {
public:
    using OffsetProvider = std::ptrdiff_t (*)(
        const char* module_name,
        const char* class_name,
        const char* field_name
    );

    using ValidationFailCallback = void (*)(
        const char* module_name,
        const char* class_name,
        const char* field_name
    );

    struct ExpectedField {
        const char* module_name;
        const char* class_name;
        const char* field_name;
    };

    inline static void set_provider(OffsetProvider fn) noexcept {
        provider() = fn;
    }

    inline static void register_offset(
        const char* module_name,
        const char* class_name,
        const char* field_name,
        std::ptrdiff_t offset
    ) {
        if (!module_name || !class_name || !field_name) return;
        cache()[module_name][class_name][field_name] = offset;
    }

    inline static void register_expected(
        const char* module_name,
        const char* class_name,
        const char* field_name
    ) {
        if (!module_name || !class_name || !field_name) return;
        expected_fields().push_back(ExpectedField{module_name, class_name, field_name});
    }

    /// Initialize cache from the live game's `SchemaSystem_001` interface via
    /// `FindTypeScopeForModule`.
    /// NOTE: Verify vfunc index 13 (`FindTypeScopeForModule`) and `UtlTsHash`
    /// offsets on live CS2 builds after major engine updates.
    inline static bool init(
        std::initializer_list<const char*> modules = {
            "client.dll",
            "engine2.dll",
            "server.dll",
            "animationsystem.dll",
            "particles.dll",
            "vphysics2.dll",
            "resourcesystem.dll",
            "materialsystem2.dll",
            "scenesystem.dll",
            "soundsystem.dll",
            "networksystem.dll",
            "schemasystem.dll",
            "pulse_system.dll",
            "worldrenderer.dll",
            "panorama.dll",
            "host.dll",
            "steamaudio.dll",
            "rendersystemdx11.dll",
            "!GlobalTypes",
        }
    ) {
#ifdef _WIN32
        if (initialized()) return true;
        HMODULE schema_mod = GetModuleHandleA("schemasystem.dll");
        if (!schema_mod) return false;

        using CreateInterfaceFn = void*(__cdecl*)(const char*, int*);
        auto create_iface = reinterpret_cast<CreateInterfaceFn>(
            GetProcAddress(schema_mod, "CreateInterface")
        );
        if (!create_iface) return false;

        void* schema_system = create_iface("SchemaSystem_001", nullptr);
        if (!schema_system) return false;

        // VERIFY ON LIVE GAME: CSchemaSystem::FindTypeScopeForModule vtable slot (typically 13).
        constexpr std::size_t kFindTypeScopeForModuleIdx = 13;
        // VERIFY ON LIVE GAME: SchemaSystemTypeScope::class_bindings UtlTsHash offset (0x560).
        constexpr std::size_t kClassBindingsOffset = 0x560;
        constexpr std::size_t kBucketsOffset = 0x60;
        constexpr std::size_t kBucketCount = 256;

        bool loaded_any = false;
        for (const char* mod_name : modules) {
            void* scope = vfunc<void*>(schema_system, kFindTypeScopeForModuleIdx, mod_name, nullptr);
            if (!scope) continue;

            auto* hash_base = reinterpret_cast<const std::uint8_t*>(scope) + kClassBindingsOffset;
            struct Bucket {
                std::uintptr_t lock;
                void* first;
                void* first_uncommitted;
            };
            struct FixedNode {
                std::uint64_t key;
                FixedNode* next;
                void* data;
            };
            struct FieldData {
                const char* name;
                void* type;
                std::int32_t offset;
                std::int32_t metadata_count;
                void* metadata;
            };
            struct ClassBinding {
                void* base;
                const char* name;
                const char* binary_name;
                const char* module_name;
                std::int32_t size;
                std::int16_t field_count;
                std::int16_t static_metadata_count;
                std::uint8_t pad0[6];
                FieldData* fields;
            };

            auto* buckets = reinterpret_cast<const Bucket*>(hash_base + kBucketsOffset);
            for (std::size_t b = 0; b < kBucketCount; ++b) {
                for (auto* node = reinterpret_cast<const FixedNode*>(buckets[b].first_uncommitted);
                     node != nullptr;
                     node = node->next)
                {
                    auto* cls = reinterpret_cast<const ClassBinding*>(node->data);
                    if (!cls || !cls->name || !cls->fields || cls->field_count <= 0) continue;
                    auto& cls_map = cache()[mod_name][cls->name];
                    for (std::int16_t fi = 0; fi < cls->field_count; ++fi) {
                        const auto& fld = cls->fields[fi];
                        if (fld.name && fld.offset >= 0) {
                            cls_map.emplace(fld.name, static_cast<std::ptrdiff_t>(fld.offset));
                        }
                    }
                    loaded_any = true;
                }
            }
        }
        initialized() = loaded_any;
        return loaded_any;
#else
        (void)modules;
        return !cache().empty();
#endif
    }

    /// Startup validation: ensures SchemaManager has loaded data (or a custom
    /// provider is installed) and checks all registered expected fields.
    inline static bool validate(ValidationFailCallback on_missing = nullptr) {
        if (!provider() && cache().empty()) {
            init();
        }
        if (!provider() && cache().empty()) {
            return false;
        }
        bool all_ok = true;
        for (const auto& ef : expected_fields()) {
            if (!find_offset(ef.module_name, ef.class_name, ef.field_name, nullptr)) {
                all_ok = false;
                if (on_missing) {
                    on_missing(ef.module_name, ef.class_name, ef.field_name);
                }
            }
        }
        return all_ok;
    }

    inline static bool find_offset(
        const char* module_name,
        const char* class_name,
        const char* field_name,
        std::ptrdiff_t* out_offset
    ) {
        if (!class_name || !field_name) return false;
        if (auto p = provider()) {
            std::ptrdiff_t off = p(module_name ? module_name : "", class_name, field_name);
            if (off >= 0) {
                if (out_offset) *out_offset = off;
                return true;
            }
            return false;
        }
        if (cache().empty()) {
            init();
        }
        auto& root = cache();
        if (module_name && module_name[0] != '\0') {
            auto mit = root.find(module_name);
            if (mit != root.end()) {
                auto cit = mit->second.find(class_name);
                if (cit != mit->second.end()) {
                    auto fit = cit->second.find(field_name);
                    if (fit != cit->second.end()) {
                        if (out_offset) *out_offset = fit->second;
                        return true;
                    }
                }
            }
            return false;
        }
        // 2-argument fallback when module was omitted: scan cached modules.
        for (const auto& [mod_key, classes] : root) {
            (void)mod_key;
            auto cit = classes.find(class_name);
            if (cit != classes.end()) {
                auto fit = cit->second.find(field_name);
                if (fit != cit->second.end()) {
                    if (out_offset) *out_offset = fit->second;
                    return true;
                }
            }
        }
        return false;
    }

    inline static std::ptrdiff_t require_offset(
        const char* module_name,
        const char* class_name,
        const char* field_name
    ) {
        std::ptrdiff_t offset = 0;
        if (find_offset(module_name, class_name, field_name, &offset)) {
            return offset;
        }
        return 0;
    }

    inline static std::ptrdiff_t require_offset(
        const char* class_name,
        const char* field_name
    ) {
        return require_offset("", class_name, field_name);
    }

    inline static void reset_for_tests() {
        cache().clear();
        expected_fields().clear();
        provider() = nullptr;
        initialized() = false;
    }

private:
    using FieldMap = std::unordered_map<std::string, std::ptrdiff_t>;
    using ClassMap = std::unordered_map<std::string, FieldMap>;
    using ModuleMap = std::unordered_map<std::string, ClassMap>;

    inline static ModuleMap& cache() {
        static ModuleMap instance;
        return instance;
    }

    inline static std::vector<ExpectedField>& expected_fields() {
        static std::vector<ExpectedField> instance;
        return instance;
    }

    inline static OffsetProvider& provider() noexcept {
        static OffsetProvider instance = nullptr;
        return instance;
    }

    inline static bool& initialized() noexcept {
        static bool instance = false;
        return instance;
    }
};

#endif // SDK_CUSTOM_SCHEMA_MANAGER

// Backward-compatible helper for legacy macros_base.hpp users.
template <typename T>
inline T& field_ref(void* base, std::ptrdiff_t off) noexcept {
    return *reinterpret_cast<T*>(reinterpret_cast<std::byte*>(base) + off);
}

} // namespace sdk

// Make SchemaManager visible unqualified inside both `sdk::*` and global scope.
using sdk::SchemaManager;

// Primary module-scoped runtime schema accessor macro.
// Accepts variadic `__VA_ARGS__` for the type so multi-argument templates
// (`std::array<T, N>`, `sdk::CUtlHashtable<K, V>`) need no helper `using` aliases.
#define SCHEMA_IN(module_name, class_name, field_name, var_name, ...) \
    __VA_ARGS__& var_name() { \
        static const auto offset = ::sdk::SchemaManager::require_offset(module_name, class_name, field_name); \
        return *reinterpret_cast<__VA_ARGS__*>(reinterpret_cast<std::uintptr_t>(this) + offset); \
    }

// Compatibility 4-argument macro (delegates to module-agnostic lookup).
#define SCHEMA(class_name, field_name, var_name, ...) \
    __VA_ARGS__& var_name() { \
        static const auto offset = ::sdk::SchemaManager::require_offset(class_name, field_name); \
        return *reinterpret_cast<__VA_ARGS__*>(reinterpret_cast<std::uintptr_t>(this) + offset); \
    }

// Static-offset macro retained for compatibility with legacy headers.
#define SCHEMA_FIELD(TYPE, NAME, OFFSET) \
    inline TYPE& NAME() noexcept { return ::sdk::field_ref<TYPE>(this, (OFFSET)); }
