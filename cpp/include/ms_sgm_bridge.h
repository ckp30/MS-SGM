#ifndef MS_SGM_BRIDGE_H
#define MS_SGM_BRIDGE_H

#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

/*
 * MS-SGM v1.0 C bridge (Layer 3 / Transport boundary).
 *
 * The Rust host owns memory and fail-stop policy; this bridge owns the
 * EMP/ag2pc authenticated-garbling context and OT setup.
 *
 * party: 1 = ALICE (garbler), 2 = BOB (evaluator)  (emp convention)
 */
void* emp_init_malicious_context(int party, int port, const char* ip);

/* Extended init (Layer 4): configures OT mode/seed and silicon dispatch hints.
 * ot_mode: "silent_ferret" (default) or "iknp".
 * ot_seed: 32-byte seed (may be NULL).
 * dispatch/tee: informational hints from HAL (may be NULL).
 */
void* emp_init_malicious_context_ex(
    int party, int port, const char* ip,
    const char* ot_mode,
    const uint8_t* ot_seed, size_t ot_seed_len,
    const char* dispatch,
    const char* tee);

/*
 * Evaluate one 64 KB streaming block.
 * - wire_buf: in/out buffer (fixed-size, reused by caller; O(1)).
 * - out_mac_valid: set true only when batch MAC verification passes.
 * Returns 0 on success, negative on error. On any error the caller MUST treat
 * output as invalid and wipe the buffer (fail-stop).
 */
int emp_stream_evaluate_block(void* raw_ctx, uint8_t* wire_buf, size_t len, bool* out_mac_valid);

void emp_destroy_context(void* raw_ctx);

#ifdef __cplusplus
}
#endif

#endif /* MS_SGM_BRIDGE_H */
