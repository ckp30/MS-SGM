#include "ms_sgm_bridge.h"

#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#if defined(__unix__) || defined(__APPLE__)
#include <unistd.h>
#endif

#ifdef MS_SGM_USE_EMP
#include <emp-tool/emp-tool.h>
#include <emp-ot/emp-ot.h>
#include "emp-ag2pc/2pc.h" /* vendored: Ferret-seed Fpre hook */

using namespace emp;
#endif

/* -------------------------------------------------------------------------- */
/*  MSGM block layout (must match docs/bytecode-format.md and bytecode.rs)    */
/* -------------------------------------------------------------------------- */
static constexpr uint32_t MSGM_MAGIC      = 0x4D53474D; /* "MSGM" */
static constexpr uint16_t MSGM_VERSION_V1 = 0x0001;
static constexpr size_t   MSGM_HEADER_SIZE = 64;
static constexpr size_t   MSGM_INSTR_SIZE  = 8;
static constexpr size_t   MSGM_BLOCK_SIZE  = 65536;
static constexpr uint8_t  OP_LOAD         = 0x01;

/* I/O mapping (circuit <-> buffer contract)
 *
 * The 64KB buffer is the single O(1) streaming block. Layout:
 *   [0..64)                         : MSGM header
 *   [64 .. 64+payload_len)          : instruction stream (8B records)
 *   [WIRE_IO_OFFSET .. +IO_BYTES)   : packed circuit I/O window (fixed)
 *
 * WIRE_IO_OFFSET is placed after the max header area at a stable location
 * within the payload-addressable region so the compiler/encoder can target it.
 * We reserve the first IO_WINDOW_BYTES of the payload area for circuit I/O
 * words and keep instructions after it when using the mapped mode. For the
 * legacy/demo encoder (instructions-only payload) we also accept extraction
 * from LOAD instruction arg0 fields.
 *
 * Mapping rule (deterministic, both sides):
 *   - Party 1 (ALICE) input bits  = bits [0 .. n1) from IO window
 *   - Party 2 (BOB)   input bits  = bits [0 .. n2) from IO window
 *     (each party supplies its own private inputs; the peer supplies theirs
 *      through the 2PC protocol, not from this buffer.)
 *   - Output bits                  = bits [0 .. n3) written back to
 *                                    IO window at OUTPUT_BIT_OFFSET.
 *
 * This keeps compiler/adaptor and runtime consistent: the encoder places
 * sensitive input words as LOAD instructions / IO-window words; the bridge
 * reads the same window to feed the circuit.
 */
static constexpr size_t WIRE_IO_OFFSET      = MSGM_HEADER_SIZE; /* byte 64 */
static constexpr size_t WIRE_IO_BYTES       = 256;  /* input+output window */
static constexpr size_t OUTPUT_BYTE_OFFSET  = WIRE_IO_OFFSET + 128; /* outputs start at +128B */

static inline bool msgm_has_magic(const uint8_t* buf, size_t len) {
    if (!buf || len < MSGM_HEADER_SIZE) return false;
    uint32_t magic = (uint32_t)buf[0] | ((uint32_t)buf[1] << 8) |
                     ((uint32_t)buf[2] << 16) | ((uint32_t)buf[3] << 24);
    return magic == MSGM_MAGIC;
}

static inline uint16_t rd_u16(const uint8_t* p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}
static inline uint32_t rd_u32(const uint8_t* p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

struct MsgmView {
    bool     valid = false;
    uint32_t block_id = 0;
    uint32_t payload_len = 0;
    uint16_t instr_count = 0;
};

static MsgmView msgm_parse(const uint8_t* buf, size_t len) {
    MsgmView v;
    if (!buf || len < MSGM_BLOCK_SIZE) return v;
    if (!msgm_has_magic(buf, len)) return v;
    uint16_t version = rd_u16(buf + 4);
    if (version != MSGM_VERSION_V1) return v;
    uint32_t payload_len = rd_u32(buf + 12);
    uint16_t instr_count = rd_u16(buf + 16);
    size_t cap = MSGM_BLOCK_SIZE - MSGM_HEADER_SIZE;
    if (payload_len > cap) return v;
    if ((size_t)instr_count * MSGM_INSTR_SIZE > payload_len) return v;
    v.valid = true;
    v.block_id = rd_u32(buf + 8);
    v.payload_len = payload_len;
    v.instr_count = instr_count;
    return v;
}

/* Extract nbits little-endian bits from a byte region. */
static inline bool get_bit_le(const uint8_t* base, size_t bit_index) {
    size_t byte = bit_index / 8;
    size_t bit  = bit_index % 8;
    return ((base[byte] >> bit) & 1u) != 0;
}
static inline void set_bit_le(uint8_t* base, size_t bit_index, bool value) {
    size_t byte = bit_index / 8;
    size_t bit  = bit_index % 8;
    uint8_t mask = (uint8_t)(1u << bit);
    if (value) base[byte] |= mask;
    else       base[byte] &= (uint8_t)~mask;
}

/* Build circuit input bits from MSGM block.
 *
 * Strategy (consistent with encoder):
 *  - First, collect 16-bit words from LOAD instructions in payload order.
 *    This is the "bytecode -> circuit input" adaptor path.
 *  - If no LOAD words are found, fall back to reading the raw IO window bytes.
 *  - Bits are mapped little-endian per word / per byte.
 */
static std::vector<bool> extract_input_bits(const uint8_t* buf, size_t len,
                                            int /*party*/, size_t nbits) {
    std::vector<bool> out(nbits, false);
    MsgmView mv = msgm_parse(buf, len);

    if (mv.valid) {
        // Collect LOAD arg0 words from instruction payload.
        std::vector<uint16_t> words;
        words.reserve(mv.instr_count);
        size_t off = MSGM_HEADER_SIZE;
        for (uint16_t i = 0; i < mv.instr_count; i++) {
            if (off + MSGM_INSTR_SIZE > MSGM_HEADER_SIZE + mv.payload_len) break;
            uint8_t opcode = buf[off + 0];
            if (opcode == OP_LOAD) {
                words.push_back(rd_u16(buf + off + 6)); // arg0
            }
            off += MSGM_INSTR_SIZE;
        }

        if (!words.empty()) {
            for (size_t bit = 0; bit < nbits; bit++) {
                size_t word_idx = bit / 16;
                size_t bit_in_word = bit % 16;
                if (word_idx >= words.size()) break;
                out[bit] = ((words[word_idx] >> bit_in_word) & 1u) != 0;
            }
            return out;
        }
        // No LOADs: fall back to IO window inside the block.
        size_t max_bytes = (len > WIRE_IO_OFFSET) ? (len - WIRE_IO_OFFSET) : 0;
        size_t need_bytes = (nbits + 7) / 8;
        if (need_bytes > max_bytes) need_bytes = max_bytes;
        for (size_t bit = 0; bit < nbits && (bit / 8) < need_bytes; bit++) {
            out[bit] = get_bit_le(buf + WIRE_IO_OFFSET, bit);
        }
        return out;
    }

    // Raw (non-MSGM) buffer fallback: read bits directly from buffer start.
    // This keeps the failstop_harness (which fills raw patterns) functional
    // while still exercising a deterministic mapping.
    for (size_t bit = 0; bit < nbits && (bit / 8) < len; bit++) {
        out[bit] = get_bit_le(buf, bit);
    }
    return out;
}

static void write_output_bits(uint8_t* buf, size_t len,
                              const std::vector<bool>& bits) {
    if (!buf || len < OUTPUT_BYTE_OFFSET + WIRE_IO_BYTES) {
        // Best-effort: write at start of output window if within buffer.
        if (!buf || len <= OUTPUT_BYTE_OFFSET) return;
    }
    size_t max_bits = (len - OUTPUT_BYTE_OFFSET) * 8;
    size_t n = bits.size() < max_bits ? bits.size() : max_bits;
    // Clear output window bytes we will touch.
    size_t out_bytes = (n + 7) / 8;
    if (OUTPUT_BYTE_OFFSET + out_bytes <= len) {
        std::memset(buf + OUTPUT_BYTE_OFFSET, 0, out_bytes);
    }
    for (size_t bit = 0; bit < n; bit++) {
        set_bit_le(buf + OUTPUT_BYTE_OFFSET, bit, bits[bit]);
    }
}

/* Zeroize a raw buffer (used only inside bridge for local temporaries). */
[[maybe_unused]] static void secure_bzero_local(void* p, size_t n) {
    volatile uint8_t* vp = (volatile uint8_t*)p;
    for (size_t i = 0; i < n; i++) vp[i] = 0;
    __asm__ __volatile__("" ::: "memory");
}

/* -------------------------------------------------------------------------- */
/*  EMP-backed implementation                                                 */
/* -------------------------------------------------------------------------- */
#ifdef MS_SGM_USE_EMP

struct MaliciousContext {
    NetIO* io = nullptr;
    C2PC<NetIO>* twopc = nullptr;
    BristolFormat* cf = nullptr;
    int party = 0;
};

#if defined(__GNUC__)
#define MS_SGM_MAYBE_UNUSED __attribute__((unused))
#else
#define MS_SGM_MAYBE_UNUSED
#endif

/* Call C2PC::online with either (in,out) or (in,out,alice_output) depending
 * on the emp-ag2pc version available at compile time. */
template <typename T>
static auto call_online_impl(T* twopc, bool* in, bool* out, bool alice_output, int)
    -> decltype(twopc->online(in, out, alice_output), void()) {
    twopc->online(in, out, alice_output);
}
template <typename T>
static auto call_online_impl(T* twopc, bool* in, bool* out, bool /*alice_output*/, long)
    -> decltype(twopc->online(in, out), void()) {
    twopc->online(in, out);
}
static void call_online(C2PC<NetIO>* twopc, bool* in, bool* out, bool alice_output) {
    call_online_impl(twopc, in, out, alice_output, 0);
}

extern "C" {

void* emp_init_malicious_context_ex(
    int party, int port, const char* ip,
    const char* ot_mode,
    const uint8_t* ot_seed, size_t ot_seed_len,
    const char* dispatch,
    const char* tee) {
    auto* ctx = new MaliciousContext();
    try {
        ctx->party = party;
        std::fprintf(stderr,
            "[ms-sgm-bridge] init party=%d port=%d ot_mode=%s seed=%s dispatch=%s tee=%s\n",
            party, port,
            (ot_mode ? ot_mode : "silent_ferret(default)"),
            (ot_seed && ot_seed_len == 32 ? "present(32B)" : "none"),
            (dispatch ? dispatch : "auto"),
            (tee ? tee : "none"));

        // NOTE: emp-ag2pc performs OT internally (Fpre). The seed/mode are
        // recorded for pipeline/config parity; real Silent-Ferret seed injection
        // requires an emp-ot Ferret API hook. We still enforce the one-seed
        // session contract on the host side.
        (void)ot_seed;
        (void)ot_seed_len;

        ctx->io = new NetIO(party == ALICE ? nullptr : ip, port);
        auto file_exists = [](const char* p) -> bool {
            if (!p || !*p) return false;
            FILE* f = std::fopen(p, "rb");
            if (!f) return false;
            std::fclose(f);
            return true;
        };
        std::string circuit_path;
        const char* circuit_env = std::getenv("MS_SGM_CIRCUIT_PATH");
        if (circuit_env && *circuit_env) {
            circuit_path = circuit_env;
        } else {
            const char* candidates[] = {
                "circuits/mem_guard_block.txt",
                "/usr/local/share/ms-sgm/circuits/mem_guard_block.txt",
                "/usr/share/ms-sgm/circuits/mem_guard_block.txt",
                nullptr
            };
            // Also try <exe-dir>/../share/ms-sgm/circuits/mem_guard_block.txt
            std::string exe_rel;
            {
                char buf[4096];
                ssize_t n = ::readlink("/proc/self/exe", buf, sizeof(buf) - 1);
                if (n > 0) {
                    buf[n] = '\0';
                    std::string exe(buf);
                    size_t slash = exe.find_last_of('/');
                    if (slash != std::string::npos) {
                        exe_rel = exe.substr(0, slash) + "/../share/ms-sgm/circuits/mem_guard_block.txt";
                    }
                }
            }
            circuit_path = "circuits/mem_guard_block.txt";
            for (int i = 0; candidates[i]; i++) {
                if (file_exists(candidates[i])) { circuit_path = candidates[i]; break; }
            }
            if (circuit_path == "circuits/mem_guard_block.txt" && !file_exists(circuit_path.c_str()) && !exe_rel.empty() && file_exists(exe_rel.c_str())) {
                circuit_path = exe_rel;
            }
        }
        std::fprintf(stderr, "[ms-sgm-bridge] circuit=%s\\n", circuit_path.c_str());
        ctx->cf = new BristolFormat(circuit_path.c_str());
        ctx->twopc = new C2PC<NetIO>(ctx->io, party, ctx->cf);

        // Offline phase: OT expansion + authenticated table prep.
        ctx->twopc->function_independent();
        ctx->twopc->function_dependent();
        return static_cast<void*>(ctx);
    } catch (...) {
        if (ctx) {
            delete ctx->twopc;
            delete ctx->cf;
            delete ctx->io;
            delete ctx;
        }
        return nullptr;
    }
}

void* emp_init_malicious_context(int party, int port, const char* ip) {
    return emp_init_malicious_context_ex(party, port, ip, nullptr, nullptr, 0, nullptr, nullptr);
}

int emp_stream_evaluate_block(void* raw_ctx, uint8_t* wire_buf, size_t len, bool* out_mac_valid) {
    auto* ctx = static_cast<MaliciousContext*>(raw_ctx);
    if (!ctx || !ctx->twopc || !ctx->cf || !wire_buf || !out_mac_valid) return -1;
    if (len < MSGM_BLOCK_SIZE) return -1;

    // Fail-closed default.
    *out_mac_valid = false;

    // If buffer looks like MSGM, it must parse/validate cleanly (fail-stop).
    if (msgm_has_magic(wire_buf, len)) {
        MsgmView mv = msgm_parse(wire_buf, len);
        if (!mv.valid) {
            std::fprintf(stderr, "[ms-sgm-bridge] malformed MSGM block -> fail-stop\n");
            return -2;
        }
    }

    // Determine this party's input width from the circuit.
    const int n1 = ctx->cf->n1;
    const int n2 = ctx->cf->n2;
    const int n3 = ctx->cf->n3;
    const size_t my_n = (ctx->party == ALICE) ? (size_t)n1 : (size_t)n2;
    if (n1 < 0 || n2 < 0 || n3 < 0) return -1;

    // Map buffer -> boolean input vector (deterministic; see I/O contract).
    std::vector<bool> in_bits = extract_input_bits(wire_buf, len, ctx->party, my_n);
    std::vector<bool> out_bits((size_t)n3, false);

    // emp-ag2pc online() indexes input by global wire id: [0..n1) = ALICE wires,
    // [n1..n1+n2) = BOB wires. Array must be sized n1+n2.
    // Fill this party's wire slots with extracted bits; zero the other party's.
    const size_t total_in = (size_t)n1 + (size_t)n2;
    std::vector<uint8_t> in_arr(total_in, 0);
    std::vector<uint8_t> out_arr((size_t)n3, 0);
    const size_t my_off = (ctx->party == ALICE) ? 0 : (size_t)n1;
    for (size_t i = 0; i < my_n && (my_off + i) < total_in; i++) {
        in_arr[my_off + i] = in_bits[i] ? 1 : 0;
    }

    try {
        // Online phase: evaluate authenticated garbled circuit.
        // On malicious MAC/check failure, emp-ag2pc throws/aborts via check;
        // we catch and report FAIL-STOP (no output release).
        call_online(ctx->twopc,
                    reinterpret_cast<bool*>(in_arr.data()),
                    reinterpret_cast<bool*>(out_arr.data()),
                    /*alice_output=*/true);

        // Only mark MAC valid after successful online() completion.
        for (size_t i = 0; i < (size_t)n3; i++) out_bits[i] = (out_arr[i] != 0);
        write_output_bits(wire_buf, len, out_bits);

        // Scrub local temporaries holding input/output bits.
        secure_bzero_local(in_arr.data(), in_arr.size());
        secure_bzero_local(out_arr.data(), out_arr.size());
        for (auto&& v : in_bits) v = false;
        for (auto&& v : out_bits) v = false;

        *out_mac_valid = true;
        return 0;
    } catch (...) {
        // Fail-stop: do NOT release outputs; caller wipes the shared buffer.
        secure_bzero_local(in_arr.data(), in_arr.size());
        secure_bzero_local(out_arr.data(), out_arr.size());
        for (auto&& v : in_bits) v = false;
        for (auto&& v : out_bits) v = false;
        *out_mac_valid = false;
        return -2;
    }
}

void emp_destroy_context(void* raw_ctx) {
    auto* ctx = static_cast<MaliciousContext*>(raw_ctx);
    if (ctx) {
        delete ctx->twopc;
        delete ctx->cf;
        delete ctx->io;
        delete ctx;
    }
}

} // extern "C"

#else  // !MS_SGM_USE_EMP -- stub backend for local dev / CI without EMP deps.

struct MaliciousContext {
    int party = 0;
    int port = 0;
    bool initialized = false;
    unsigned long eval_count = 0;
    long fail_at = -1; // -1 = never; otherwise fail when eval_count == fail_at (1-based)
};

static long read_fail_at_env() {
    const char* v = std::getenv("MS_SGM_INJECT_FAULT_AT_BLOCK");
    if (!v || !*v) return -1;
    char* end = nullptr;
    long n = std::strtol(v, &end, 10);
    if (end == v || n < 0) return -1;
    return n;
}

/* Stub "circuit" dimensions mirror circuits/mem_guard_block.txt (32,32,33). */
static constexpr size_t STUB_N1 = 32;
static constexpr size_t STUB_N2 = 32;
static constexpr size_t STUB_N3 = 33;

extern "C" {

void* emp_init_malicious_context_ex(
    int party, int port, const char* /*ip*/,
    const char* ot_mode,
    const uint8_t* ot_seed, size_t ot_seed_len,
    const char* dispatch,
    const char* tee) {
    auto* ctx = new MaliciousContext();
    ctx->party = party;
    ctx->port = port;
    ctx->initialized = true;
    ctx->eval_count = 0;
    ctx->fail_at = read_fail_at_env();
    std::fprintf(stderr,
        "[ms-sgm-bridge] STUB init party=%d port=%d ot_mode=%s seed=%s dispatch=%s tee=%s (no real crypto)\n",
        party, port,
        (ot_mode ? ot_mode : "silent_ferret(default)"),
        (ot_seed && ot_seed_len == 32 ? "present(32B)" : "none"),
        (dispatch ? dispatch : "auto"),
        (tee ? tee : "none"));
    if (ctx->fail_at >= 0) {
        std::fprintf(stderr, "[ms-sgm-bridge] STUB fault injection armed: fail at block #%ld\n", ctx->fail_at);
    }
    return static_cast<void*>(ctx);
}

void* emp_init_malicious_context(int party, int port, const char* ip) {
    return emp_init_malicious_context_ex(party, port, ip, nullptr, nullptr, 0, nullptr, nullptr);
}

int emp_stream_evaluate_block(void* raw_ctx, uint8_t* wire_buf, size_t len, bool* out_mac_valid) {
    auto* ctx = static_cast<MaliciousContext*>(raw_ctx);
    if (!ctx || !ctx->initialized || !wire_buf || !out_mac_valid) return -1;
    if (len < 64) return -1;

    // Fail-closed default.
    *out_mac_valid = false;
    ctx->eval_count++;

    // If buffer looks like MSGM, it must parse/validate cleanly (fail-stop).
    if (msgm_has_magic(wire_buf, len)) {
        MsgmView mv = msgm_parse(wire_buf, len);
        if (!mv.valid) {
            std::fprintf(stderr, "[ms-sgm-bridge] STUB malformed MSGM block -> fail-stop\n");
            return -2;
        }
    }

    // Test hook: simulate malicious tampering / MAC mismatch.
    // NOT a security feature; used only for fail-stop end-to-end validation.
    if (ctx->fail_at >= 0 && static_cast<long>(ctx->eval_count) == ctx->fail_at) {
        std::fprintf(stderr,
            "[ms-sgm-bridge] STUB injected fault at block #%lu -> MAC INVALID (fail-stop)\n",
            ctx->eval_count);
        return -2;
    }

    // Deterministic mapping demo (consistent with runtime contract):
    // - Parse MSGM if present and extract input bits from LOAD instructions.
    // - Otherwise read raw bits.
    // - "Evaluate" mem_guard-style output: copy first 32 input bits into output
    //   and set bit 32 as a simple parity tag (NOT SECURE; stub only).
    const size_t my_n = (ctx->party == 2) ? STUB_N2 : STUB_N1;
    std::vector<bool> in_bits = extract_input_bits(wire_buf, len, ctx->party, my_n);
    std::vector<bool> out_bits(STUB_N3, false);
    for (size_t i = 0; i < STUB_N1 && i < in_bits.size() && i < out_bits.size(); i++) {
        out_bits[i] = in_bits[i];
    }
    bool parity = false;
    for (size_t i = 0; i < my_n && i < in_bits.size(); i++) parity ^= in_bits[i];
    if (STUB_N3 > 0) out_bits[STUB_N3 - 1] = parity;

    // Only write outputs for well-formed MSGM blocks (keeps raw-harness buffer
    // semantics intact) or when buffer is large enough for the IO window.
    MsgmView mv = msgm_parse(wire_buf, len);
    if (mv.valid) {
        write_output_bits(wire_buf, len, out_bits);
    }

    // Scrub local temporaries (best-effort for bool vectors).
    for (auto&& v : in_bits) v = false;
    for (auto&& v : out_bits) v = false;

    *out_mac_valid = true;
    return 0;
}

void emp_destroy_context(void* raw_ctx) {
    auto* ctx = static_cast<MaliciousContext*>(raw_ctx);
    delete ctx;
}

} // extern "C"

#endif // MS_SGM_USE_EMP
