// Static runtime header for cs2-sdk (built on macros_base.hpp).
// This file is copied verbatim into sdk/runtime.hpp — it is NOT generated.
//
// Provides:
//   - Source 2 engine math, handle, string, and container types (verified CS2 layouts)
//   - Pluggable sdk::SchemaManager with (module, class, field) cache, live
//     CSchemaSystemTypeScope traversal, get_offset(), and validate()
//   - Runtime ConVar types (sdk::CConVar, sdk::CVarValue, sdk::FCVAR_*)
//   - SCHEMA_IN(module, class, field, name, ...) and SCHEMA(class, field, name, ...) macros
//   - sdk::find(), sdk::find_rel32(), sdk::resolve_rip() runtime IDA-pattern scanners
//   - sdk::get_interface<T>(), sdk::vfunc<Ret>(this, idx, ...), sdk::fnv1a::hash()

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
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

// Struct padding helper (unique member name per line).
#define SDK_CONCAT_IMPL(a, b) a##b
#define SDK_CONCAT(a, b) SDK_CONCAT_IMPL(a, b)
#define SDK_PAD(size) private: char SDK_CONCAT(_sdk_pad_, __LINE__)[size]; public:
#ifndef PAD
#define PAD(size) SDK_PAD(size)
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
    static constexpr std::uint32_t kIndexMask = 0x7FFF;

    std::uint32_t m_Handle;

    std::uint32_t GetIndex() const noexcept { return m_Handle & kIndexMask; }
    std::uint32_t GetSerial() const noexcept { return m_Handle >> 15; }
    bool IsValid() const noexcept { return m_Handle != kInvalid; }

    // snake_case aliases
    std::uint32_t get_entry_index() const noexcept { return GetIndex(); }
    std::uint32_t get_serial() const noexcept { return GetSerial(); }
    bool is_valid() const noexcept { return IsValid(); }

    T* Get() const noexcept {
        return IsValid() ? static_cast<T*>(CS2_GetEntityByHandle(m_Handle)) : nullptr;
    }
    T* get() const noexcept { return Get(); }

    bool operator==(const CHandle& o) const noexcept { return m_Handle == o.m_Handle; }
    bool operator!=(const CHandle& o) const noexcept { return m_Handle != o.m_Handle; }
};
static_assert(sizeof(CHandle<int>) == 4, "CHandle must be 4 bytes");

struct CEntityHandle {
    static constexpr std::uint32_t kInvalid = 0xFFFFFFFF;
    static constexpr std::uint32_t kIndexMask = 0x7FFF;

    std::uint32_t m_Handle;

    std::uint32_t GetIndex() const noexcept { return m_Handle & kIndexMask; }
    std::uint32_t GetSerial() const noexcept { return m_Handle >> 15; }
    bool IsValid() const noexcept { return m_Handle != kInvalid; }

    std::uint32_t get_entry_index() const noexcept { return GetIndex(); }
    std::uint32_t get_serial() const noexcept { return GetSerial(); }
    bool is_valid() const noexcept { return IsValid(); }

    void* Get() const noexcept {
        return IsValid() ? CS2_GetEntityByHandle(m_Handle) : nullptr;
    }
    void* get() const noexcept { return Get(); }

    bool operator==(const CEntityHandle& o) const noexcept { return m_Handle == o.m_Handle; }
    bool operator!=(const CEntityHandle& o) const noexcept { return m_Handle != o.m_Handle; }
};
static_assert(sizeof(CEntityHandle) == 4, "CEntityHandle must be 4 bytes");
using CBaseHandle = CEntityHandle;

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

// Containers (compatible with forward-declared T; verified CS2 x64 memory layout)
template <typename T, typename A = void*>
struct CUtlVector {
    int size;
    char _pad0[4];
    T* data_ptr;
    int capacity;
    int flags;

    int count() const noexcept { return size; }
    T* data() noexcept { return data_ptr; }
    const T* data() const noexcept { return data_ptr; }
    bool empty() const noexcept { return size <= 0 || !data_ptr; }

    T& at(int i) noexcept { return data_ptr[i]; }
    const T& at(int i) const noexcept { return data_ptr[i]; }
    T* at_ptr(int i) noexcept { return (data_ptr && i >= 0 && i < size) ? &data_ptr[i] : nullptr; }
    const T* at_ptr(int i) const noexcept { return (data_ptr && i >= 0 && i < size) ? &data_ptr[i] : nullptr; }

    T& operator[](int i) noexcept { return data_ptr[i]; }
    const T& operator[](int i) const noexcept { return data_ptr[i]; }

    T* begin() noexcept { return data_ptr; }
    T* end() noexcept { return data_ptr ? data_ptr + size : nullptr; }
    const T* begin() const noexcept { return data_ptr; }
    const T* end() const noexcept { return data_ptr ? data_ptr + size : nullptr; }
};
static_assert(sizeof(CUtlVector<std::byte>) == 0x18, "CUtlVector size mismatch");
static_assert(offsetof(CUtlVector<std::byte>, data_ptr) == 0x8, "CUtlVector::data_ptr offset mismatch");

template <typename T>
struct CUtlLeanVector {
    int size;
    int capacity;
    T* data_ptr;

    int count() const noexcept { return size; }
    T* data() noexcept { return data_ptr; }
    const T* data() const noexcept { return data_ptr; }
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
    int size;
    char _pad0[4];
    T* data_ptr;
    int capacity;
    int flags;

    int count() const noexcept { return size; }
    T* data() noexcept { return data_ptr; }
    const T* data() const noexcept { return data_ptr; }
    bool empty() const noexcept { return size <= 0 || !data_ptr; }
    T& operator[](int i) noexcept { return data_ptr[i]; }
    const T& operator[](int i) const noexcept { return data_ptr[i]; }
    T* begin() noexcept { return data_ptr; }
    T* end() noexcept { return data_ptr ? data_ptr + size : nullptr; }
    const T* begin() const noexcept { return data_ptr; }
    const T* end() const noexcept { return data_ptr ? data_ptr + size : nullptr; }
};

template <typename T>
using C_UtlVectorEmbeddedNetworkVar = CUtlVectorEmbeddedNetworkVar<T>;

template <typename T, typename A = void*>
struct CNetworkUtlVectorBase {
    int size;
    char _pad0[4];
    T* data_ptr;

    int count() const noexcept { return size; }
    T* data() noexcept { return data_ptr; }
    const T* data() const noexcept { return data_ptr; }
    bool empty() const noexcept { return size <= 0 || !data_ptr; }
    T& at(int i) noexcept { return data_ptr[i]; }
    const T& at(int i) const noexcept { return data_ptr[i]; }
    T* at_ptr(int i) noexcept { return (data_ptr && i >= 0 && i < size) ? &data_ptr[i] : nullptr; }
    const T* at_ptr(int i) const noexcept { return (data_ptr && i >= 0 && i < size) ? &data_ptr[i] : nullptr; }
    T& operator[](int i) noexcept { return data_ptr[i]; }
    const T& operator[](int i) const noexcept { return data_ptr[i]; }
    T* begin() noexcept { return data_ptr; }
    T* end() noexcept { return data_ptr ? data_ptr + size : nullptr; }
    const T* begin() const noexcept { return data_ptr; }
    const T* end() const noexcept { return data_ptr ? data_ptr + size : nullptr; }
};

template <typename T>
using C_NetworkUtlVectorBase = CNetworkUtlVectorBase<T>;

// Protobuf RepeatedPtrField<T> (used in CUserCmd / subtick steps)
template <typename T>
struct RepeatedPtrField {
    struct Rep {
        int allocated_size;
        char _pad0[4];
        T* elements[1];
    };

    void* arena;
    int current_size;
    int total_size;
    Rep* rep;

    int size() const noexcept { return current_size; }
    int capacity() const noexcept { return rep ? rep->allocated_size : 0; }
    T* at(int i) const noexcept {
        return (rep && i >= 0 && i < current_size) ? rep->elements[i] : nullptr;
    }
    T* operator[](int i) const noexcept { return at(i); }
};
static_assert(sizeof(RepeatedPtrField<void>) == 0x18, "RepeatedPtrField size mismatch");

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

// Math types (kept aggregate-initializable and trivial for union compatibility)
struct fltx4 {
    std::uint32_t v[4];
};

struct Vector {
    float x, y, z;

    constexpr Vector operator+(const Vector& o) const noexcept { return {x + o.x, y + o.y, z + o.z}; }
    constexpr Vector operator-(const Vector& o) const noexcept { return {x - o.x, y - o.y, z - o.z}; }
    constexpr Vector operator*(float s) const noexcept { return {x * s, y * s, z * s}; }
    constexpr Vector operator/(float s) const noexcept { return {x / s, y / s, z / s}; }
    constexpr Vector& operator+=(const Vector& o) noexcept { x += o.x; y += o.y; z += o.z; return *this; }
    constexpr Vector& operator-=(const Vector& o) noexcept { x -= o.x; y -= o.y; z -= o.z; return *this; }
    constexpr bool is_zero() const noexcept { return x == 0.0f && y == 0.0f && z == 0.0f; }
    float length() const noexcept { return std::sqrt(x * x + y * y + z * z); }
    float length_2d() const noexcept { return std::sqrt(x * x + y * y); }
    float dist_to(const Vector& o) const noexcept { return (*this - o).length(); }
};

struct Vector2D {
    float x, y;

    constexpr Vector2D operator+(const Vector2D& o) const noexcept { return {x + o.x, y + o.y}; }
    constexpr Vector2D operator-(const Vector2D& o) const noexcept { return {x - o.x, y - o.y}; }
    constexpr Vector2D operator*(float s) const noexcept { return {x * s, y * s}; }
    constexpr bool is_zero() const noexcept { return x == 0.0f && y == 0.0f; }
    float length() const noexcept { return std::sqrt(x * x + y * y); }
};

struct Vector4D {
    float x, y, z, w;
};

struct QAngle {
    float x, y, z;

    constexpr QAngle operator+(const QAngle& o) const noexcept { return {x + o.x, y + o.y, z + o.z}; }
    constexpr QAngle operator-(const QAngle& o) const noexcept { return {x - o.x, y - o.y, z - o.z}; }
    constexpr QAngle operator*(float s) const noexcept { return {x * s, y * s, z * s}; }
    constexpr QAngle& operator+=(const QAngle& o) noexcept { x += o.x; y += o.y; z += o.z; return *this; }
    constexpr QAngle& operator-=(const QAngle& o) noexcept { x -= o.x; y -= o.y; z -= o.z; return *this; }
    constexpr bool is_zero() const noexcept { return x == 0.0f && y == 0.0f && z == 0.0f; }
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
using ::CBaseHandle;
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
using ::RepeatedPtrField;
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
// Optional diagnostic logger hook (silent by default — zero external deps)
// ----------------------------------------------------------------------------

using LogCallback = void (*)(const char* level, const char* message);

namespace detail {

inline LogCallback& log_callback() noexcept {
    static LogCallback cb = nullptr;
    return cb;
}

inline void log(const char* level, const char* message) noexcept {
    if (auto cb = log_callback()) {
        cb(level, message);
    }
}

inline void log(const char* level, const std::string& message) noexcept {
    if (auto cb = log_callback()) {
        cb(level, message.c_str());
    }
}

} // namespace detail

inline void set_logger(LogCallback cb) noexcept {
    detail::log_callback() = cb;
}

// ----------------------------------------------------------------------------
// FNV-1a 64-bit compile-time / runtime hash (used for ConVar cache, etc.)
// ----------------------------------------------------------------------------

namespace fnv1a {

inline constexpr std::uint64_t kBasis = 14695981039346656037ULL;
inline constexpr std::uint64_t kPrime = 1099511628211ULL;

constexpr std::uint64_t hash(std::string_view sv) noexcept {
    std::uint64_t h = kBasis;
    for (char c : sv) {
        h ^= static_cast<std::uint64_t>(static_cast<unsigned char>(c));
        h *= kPrime;
    }
    return h;
}

constexpr std::uint64_t hash(const char* str) noexcept {
    if (!str) return 0;
    std::uint64_t h = kBasis;
    while (*str) {
        h ^= static_cast<std::uint64_t>(static_cast<unsigned char>(*str++));
        h *= kPrime;
    }
    return h;
}

} // namespace fnv1a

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
// Runtime IDA-style pattern scanner & RIP-relative address resolver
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

inline void* resolve_rip(void* addr, std::size_t rel_off = 3, std::size_t insn_len = 7) noexcept {
    if (!addr) return nullptr;
    auto* base = reinterpret_cast<std::uint8_t*>(addr);
    std::int32_t disp = 0;
    std::memcpy(&disp, base + rel_off, sizeof(disp));
    return base + insn_len + disp;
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
// Live Source 2 SchemaSystem memory layouts (verified on live CS2 builds)
// ----------------------------------------------------------------------------

struct CSchemaField {
    const char* sz_name;
    void* p_type;
    std::int32_t n_offset;
    std::int32_t n_metadata_size;
    void* p_metadata;
};
static_assert(sizeof(CSchemaField) == 0x20, "CSchemaField size mismatch");

struct CSchemaClassBinding {
    void* p_base;                     // +0x00
    const char* sz_name;              // +0x08
    const char* sz_binary_name;       // +0x10
    const char* sz_module_name;       // +0x18
    std::int32_t n_size;              // +0x20
    std::uint16_t u_num_fields;       // +0x24
    std::uint16_t u_static_meta_cnt;  // +0x26
    std::uint8_t _pad0[0x8];          // +0x28
    CSchemaField* p_fields;           // +0x30
};
static_assert(offsetof(CSchemaClassBinding, sz_name) == 0x08, "CSchemaClassBinding::sz_name offset mismatch");
static_assert(offsetof(CSchemaClassBinding, u_num_fields) == 0x24, "CSchemaClassBinding::u_num_fields offset mismatch");
static_assert(offsetof(CSchemaClassBinding, p_fields) == 0x30, "CSchemaClassBinding::p_fields offset mismatch");

struct CSchemaDeclaredClass {
    std::uint8_t _pad0[0x20];
    CSchemaClassBinding* p_class;
};

struct CSchemaDeclaredClassEntry {
    std::uint64_t n_hash[2];
    CSchemaDeclaredClass* p_declared_class;
};
static_assert(sizeof(CSchemaDeclaredClassEntry) == 0x18, "CSchemaDeclaredClassEntry size mismatch");

struct CSchemaSystemTypeScope {
    void* vtable;
    char sz_name[256];
    std::uint8_t _pad0[0x368];
    std::uint16_t u_num_declared_classes;
    std::uint8_t _pad1[0x6];
    CSchemaDeclaredClassEntry* p_declared_classes;
};
static_assert(offsetof(CSchemaSystemTypeScope, sz_name) == 0x8, "CSchemaSystemTypeScope::sz_name offset mismatch");
static_assert(offsetof(CSchemaSystemTypeScope, u_num_declared_classes) == 0x470, "CSchemaSystemTypeScope::u_num_declared_classes offset mismatch");
static_assert(offsetof(CSchemaSystemTypeScope, p_declared_classes) == 0x478, "CSchemaSystemTypeScope::p_declared_classes offset mismatch");

// ----------------------------------------------------------------------------
// Live Source 2 ConVar types & runtime CCvar walker (tier0.dll VEngineCvar007)
// Offsets verified against CS2 tier0.dll (see src/analysis/convars.rs).
// ----------------------------------------------------------------------------

enum ConVarFlags : std::uint32_t {
    FCVAR_NONE                    = 0,
    FCVAR_LINKED_CONCOMMAND       = 1u << 0,
    FCVAR_DEVELOPMENTONLY         = 1u << 1,
    FCVAR_GAMEDLL                 = 1u << 2,
    FCVAR_CLIENTDLL               = 1u << 3,
    FCVAR_HIDDEN                  = 1u << 4,
    FCVAR_PROTECTED               = 1u << 5,
    FCVAR_SPONLY                  = 1u << 6,
    FCVAR_ARCHIVE                 = 1u << 7,
    FCVAR_NOTIFY                  = 1u << 8,
    FCVAR_USERINFO                = 1u << 9,
    FCVAR_UNLOGGED                = 1u << 11,
    FCVAR_REPLICATED              = 1u << 13,
    FCVAR_CHEAT                   = 1u << 14,
    FCVAR_PER_USER                = 1u << 15,
    FCVAR_DEMO                    = 1u << 16,
    FCVAR_DONTRECORD              = 1u << 17,
    FCVAR_RELEASE                 = 1u << 19,
    FCVAR_MENUBAR_ITEM            = 1u << 20,
    FCVAR_VCONSOLE_FUZZY_MATCHING = 1u << 23,
    FCVAR_SERVER_CAN_EXECUTE      = 1u << 24,
    FCVAR_SERVER_CANNOT_QUERY     = 1u << 26,
    FCVAR_VCONSOLE_SET_FOCUS      = 1u << 27,
    FCVAR_CLIENTCMD_CAN_EXECUTE   = 1u << 28,
    FCVAR_EXECUTE_PER_TICK        = 1u << 29,
};

enum class EConVarType : std::uint16_t {
    Bool    = 0,
    Int16   = 1,
    UInt16  = 2,
    Int32   = 3,
    UInt32  = 4,
    Int64   = 5,
    UInt64  = 6,
    Float32 = 7,
    Float64 = 8,
    String  = 9,
    Color   = 10,
    Vector2 = 11,
    Vector3 = 12,
    Vector4 = 13,
    QAngle  = 14,
};

union CVarValue {
    bool bool_val;
    std::int16_t int16_val;
    std::uint16_t uint16_val;
    std::int32_t int32_val;
    std::uint32_t uint32_val;
    std::int64_t int64_val;
    std::uint64_t uint64_val;
    float float_val;
    double double_val;
    const char* str_val;
    Color clr_val;
    Vector2D vec2_val;
    Vector vec3_val;
    Vector4D vec4_val;
    QAngle ang_val;
};

struct CConVar {
    const char* name;         // +0x00
    std::uint8_t _pad0[0x18]; // +0x08
    const char* description;  // +0x20
    EConVarType type;         // +0x28
    std::uint8_t _pad1[0x6];  // +0x2A
    std::uint32_t flags;      // +0x30
    std::uint8_t _pad2[0x24]; // +0x34
    CVarValue value;          // +0x58
};
static_assert(offsetof(CConVar, description) == 0x20, "CConVar::description offset mismatch");
static_assert(offsetof(CConVar, type) == 0x28, "CConVar::type offset mismatch");
static_assert(offsetof(CConVar, flags) == 0x30, "CConVar::flags offset mismatch");
static_assert(offsetof(CConVar, value) == 0x58, "CConVar::value offset mismatch");

namespace detail {

class ConVarCache {
public:
    inline static bool populate_from_cvar(const void* cvar_instance) noexcept {
        if (!cvar_instance) return false;
        auto base = reinterpret_cast<std::uintptr_t>(cvar_instance);

        // CCvar linked-list storage (verified against tier0.dll):
        //   +0x50: array base (stride 16: { CConVar* data @+0, u16 prev @+8, u16 next @+10 })
        //   +0x58: list head index (u16, 0xFFFF = end)
        constexpr std::uintptr_t kListBaseOff = 0x50;
        constexpr std::uintptr_t kListHeadOff = 0x58;
        constexpr std::size_t kElemStride = 16;
        constexpr std::uintptr_t kElemNextOff = 10;
        constexpr std::uint16_t kListEnd = 0xFFFF;
        constexpr std::size_t kMaxWalk = 200000;

        auto list_base = *reinterpret_cast<const std::uintptr_t*>(base + kListBaseOff);
        if (!list_base) return false;

        auto idx = *reinterpret_cast<const std::uint16_t*>(base + kListHeadOff);
        auto& tbl = map();
        tbl.clear();

        std::size_t seen = 0;
        while (idx != kListEnd && seen < kMaxWalk) {
            ++seen;
            std::uintptr_t elem = list_base + static_cast<std::uintptr_t>(idx) * kElemStride;
            auto* cv = *reinterpret_cast<CConVar* const*>(elem);
            auto next = *reinterpret_cast<const std::uint16_t*>(elem + kElemNextOff);
            if (cv && cv->name && cv->name[0] != '\0') {
                tbl.emplace(fnv1a::hash(cv->name), cv);
            }
            if (next == idx) break;
            idx = next;
        }
        return !tbl.empty();
    }

    inline static CConVar* find(const void* cvar_instance, const char* name) noexcept {
        if (!name || !name[0]) return nullptr;
        auto& tbl = map();
        if (tbl.empty() && cvar_instance) {
            populate_from_cvar(cvar_instance);
        }
        auto it = tbl.find(fnv1a::hash(name));
        return it != tbl.end() ? it->second : nullptr;
    }

    inline static std::size_t count() noexcept {
        return map().size();
    }

private:
    inline static std::unordered_map<std::uint64_t, CConVar*>& map() {
        static std::unordered_map<std::uint64_t, CConVar*> instance;
        return instance;
    }
};

} // namespace detail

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

    /// Alias of `init(...)` matching `sdk::setup()` naming style.
    inline static bool setup() {
        return init();
    }

    inline static bool setup(std::initializer_list<const char*> modules) {
        return init(modules);
    }

    /// Initialize cache from the live game's `SchemaSystem_001` interface using
    /// all standard Source 2 module scopes.
    inline static bool init() {
        static constexpr const char* kDefaultModules[] = {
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
        };
        return init_range(kDefaultModules, sizeof(kDefaultModules) / sizeof(kDefaultModules[0]));
    }

    /// Initialize cache from an explicit list of Source 2 module scopes.
    /// Walks `CSchemaSystemTypeScope::p_declared_classes` (+0x470/+0x478) first,
    /// falling back to `UtlTsHash` (+0x560) if needed.
    inline static bool init(std::initializer_list<const char*> modules) {
        return init_range(modules.begin(), modules.size());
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

    inline static std::optional<std::ptrdiff_t> get_offset(
        const char* module_name,
        const char* class_name,
        const char* field_name
    ) {
        std::ptrdiff_t offset = 0;
        if (find_offset(module_name, class_name, field_name, &offset)) {
            return offset;
        }
        log_missing_once(module_name, class_name, field_name);
        return std::nullopt;
    }

    inline static std::optional<std::ptrdiff_t> get_offset(
        const char* class_name,
        const char* field_name
    ) {
        return get_offset("", class_name, field_name);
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
        log_missing_once(module_name, class_name, field_name);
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
        {
            std::lock_guard<std::mutex> lock(missing_mutex());
            reported_missing().clear();
        }
        provider() = nullptr;
        initialized() = false;
    }

private:
    using FieldMap = std::unordered_map<std::string, std::ptrdiff_t>;
    using ClassMap = std::unordered_map<std::string, FieldMap>;
    using ModuleMap = std::unordered_map<std::string, ClassMap>;

    inline static bool init_range(const char* const* modules, std::size_t count) {
#ifdef _WIN32
        if (initialized()) return true;
        void* schema_system = get_interface<void>("schemasystem.dll", "SchemaSystem_001");
        if (!schema_system) return false;

        // CSchemaSystem vtable slots (verified on live CS2):
        //   slot 11: GlobalTypeScope()
        //   slot 13: FindTypeScopeForModule(const char* name, void* unk)
        constexpr std::size_t kGlobalTypeScopeIdx = 11;
        constexpr std::size_t kFindTypeScopeForModuleIdx = 13;

        bool loaded_any = false;
        for (std::size_t i = 0; i < count; ++i) {
            const char* mod_name = modules[i];
            if (!mod_name) continue;
            void* scope_ptr = nullptr;
            if (std::strcmp(mod_name, "!GlobalTypes") == 0) {
                scope_ptr = vfunc<void*>(schema_system, kGlobalTypeScopeIdx);
                if (!scope_ptr) {
                    scope_ptr = vfunc<void*>(schema_system, kFindTypeScopeForModuleIdx, mod_name, nullptr);
                }
            } else {
                scope_ptr = vfunc<void*>(schema_system, kFindTypeScopeForModuleIdx, mod_name, nullptr);
            }
            if (!scope_ptr) continue;

            if (populate_scope_declared_classes(mod_name, reinterpret_cast<const CSchemaSystemTypeScope*>(scope_ptr))) {
                loaded_any = true;
            } else if (populate_scope_utl_hash(mod_name, scope_ptr)) {
                loaded_any = true;
            }
        }
        initialized() = loaded_any;
        return loaded_any;
#else
        (void)modules;
        (void)count;
        return !cache().empty();
#endif
    }

    inline static bool populate_scope_declared_classes(
        const char* mod_name,
        const CSchemaSystemTypeScope* scope
    ) {
        if (!scope || !scope->p_declared_classes || scope->u_num_declared_classes == 0) {
            return false;
        }
        if (scope->u_num_declared_classes > 32768) {
            return false;
        }
        bool loaded_any = false;
        for (std::uint16_t i = 0; i < scope->u_num_declared_classes; ++i) {
            auto* decl = scope->p_declared_classes[i].p_declared_class;
            if (!decl) continue;
            auto* cls = decl->p_class;
            if (!cls || !cls->sz_name || !cls->p_fields || cls->u_num_fields == 0) continue;

            auto& cls_map = cache()[mod_name][cls->sz_name];
            for (std::uint16_t fi = 0; fi < cls->u_num_fields; ++fi) {
                const auto& fld = cls->p_fields[fi];
                if (fld.sz_name && fld.n_offset >= 0) {
                    cls_map.emplace(fld.sz_name, static_cast<std::ptrdiff_t>(fld.n_offset));
                }
            }
            loaded_any = true;
        }
        return loaded_any;
    }

    inline static bool populate_scope_utl_hash(const char* mod_name, const void* scope) {
        constexpr std::size_t kClassBindingsOffset = 0x560;
        constexpr std::size_t kBucketsOffset = 0x60;
        constexpr std::size_t kBucketCount = 256;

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

        auto* buckets = reinterpret_cast<const Bucket*>(hash_base + kBucketsOffset);
        bool loaded_any = false;
        for (std::size_t b = 0; b < kBucketCount; ++b) {
            for (auto* node = reinterpret_cast<const FixedNode*>(buckets[b].first_uncommitted);
                 node != nullptr;
                 node = node->next)
            {
                auto* cls = reinterpret_cast<const CSchemaClassBinding*>(node->data);
                if (!cls || !cls->sz_name || !cls->p_fields || cls->u_num_fields == 0) continue;
                auto& cls_map = cache()[mod_name][cls->sz_name];
                for (std::uint16_t fi = 0; fi < cls->u_num_fields; ++fi) {
                    const auto& fld = cls->p_fields[fi];
                    if (fld.sz_name && fld.n_offset >= 0) {
                        cls_map.emplace(fld.sz_name, static_cast<std::ptrdiff_t>(fld.n_offset));
                    }
                }
                loaded_any = true;
            }
        }
        return loaded_any;
    }

    inline static void log_missing_once(
        const char* module_name,
        const char* class_name,
        const char* field_name
    ) {
        if (!detail::log_callback()) return;
        std::string key;
        if (module_name && module_name[0] != '\0') {
            key.append(module_name);
            key.append("::");
        }
        key.append(class_name ? class_name : "<null>");
        key.append("::");
        key.append(field_name ? field_name : "<null>");

        std::lock_guard<std::mutex> lock(missing_mutex());
        if (reported_missing().insert(key).second) {
            detail::log("warn", "SchemaManager: missing offset for " + key);
        }
    }

    inline static ModuleMap& cache() {
        static ModuleMap instance;
        return instance;
    }

    inline static std::vector<ExpectedField>& expected_fields() {
        static std::vector<ExpectedField> instance;
        return instance;
    }

    inline static std::mutex& missing_mutex() {
        static std::mutex instance;
        return instance;
    }

    inline static std::unordered_set<std::string>& reported_missing() {
        static std::unordered_set<std::string> instance;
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
