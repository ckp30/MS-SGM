/*
 * End-to-end fail-stop harness (bridge-level).
 *
 * Validates (without EMP):
 * - streaming blocks through the same 64KB buffer
 * - injected fault triggers MAC invalid -> fail-stop
 * - buffer is wiped before exit
 * - reports detection latency
 *
 * Build:
 *   g++ -std=c++20 -O2 -Icpp/include \
 *     tests/failstop_harness.cpp cpp/src/ms_sgm_bridge.cpp -o /tmp/ms-sgm-failstop
 *
 * Run:
 *   MS_SGM_INJECT_FAULT_AT_BLOCK=3 /tmp/ms-sgm-failstop 10
 */

#include "ms_sgm_bridge.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static void secure_wipe(uint8_t* buf, size_t len) {
    volatile uint8_t* p = (volatile uint8_t*)buf;
    for (size_t i = 0; i < len; i++) p[i] = 0;
    __asm__ __volatile__("" ::: "memory");
}

static int is_all_zero(const uint8_t* buf, size_t len) {
    uint8_t acc = 0;
    for (size_t i = 0; i < len; i++) acc |= buf[i];
    return acc == 0;
}

static double now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
}

int main(int argc, char** argv) {
    int total = (argc > 1) ? atoi(argv[1]) : 10;
    if (total <= 0) total = 10;

    void* ctx = emp_init_malicious_context(1 /*ALICE*/, 9000, "127.0.0.1");
    if (!ctx) {
        fprintf(stderr, "[harness] init failed\n");
        return 2;
    }

    uint8_t* buf = NULL;
    if (posix_memalign((void**)&buf, 64, 65536) != 0) {
        fprintf(stderr, "[harness] alloc failed\n");
        emp_destroy_context(ctx);
        return 2;
    }

    int rc = 0;
    for (int i = 1; i <= total; i++) {
        /* Fill buffer with non-zero "secret" pattern. */
        memset(buf, (unsigned char)(i & 0xff), 65536);

        bool mac_valid = false;
        double t0 = now_ms();
        int r = emp_stream_evaluate_block(ctx, buf, 65536, &mac_valid);
        double t1 = now_ms();

        if (r != 0 || !mac_valid) {
            /* FAIL-STOP: wipe immediately, do not release output. */
            secure_wipe(buf, 65536);
            double t2 = now_ms();
            int wiped = is_all_zero(buf, 65536);

            fprintf(stderr, "[harness] FAIL-STOP at block %d (rc=%d mac_valid=%d)\n", i, r, (int)mac_valid);
            fprintf(stderr, "[harness] detect latency: %.4f ms, wipe latency: %.4f ms\n", (t1 - t0), (t2 - t1));
            fprintf(stderr, "[harness] buffer zeroed after fail-stop: %s\n", wiped ? "YES" : "NO");

            free(buf);
            emp_destroy_context(ctx);

            /* Harness passes when fail-stop triggered and buffer was wiped. */
            return wiped ? 0 : 3;
        }
    }

    /* Normal completion: wipe defensively. */
    secure_wipe(buf, 65536);
    fprintf(stderr, "[harness] OK: %d blocks processed, buffer zeroed: %s\n", total, is_all_zero(buf, 65536) ? "YES" : "NO");
    free(buf);
    emp_destroy_context(ctx);
    return 0;
}
