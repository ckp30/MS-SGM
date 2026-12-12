#include <emp-tool/emp-tool.h>
#include <emp-ot/emp-ot.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
using namespace emp;

static block seed_from_bytes(const uint8_t* b) {
    // use first 16 bytes as block seed (emp block is 128-bit)
    return makeBlock(((uint64_t*)b)[1], ((uint64_t*)b)[0]);
}

int main(int argc, char** argv) {
    int party = argc > 1 ? atoi(argv[1]) : 1;
    int port = argc > 2 ? atoi(argv[2]) : 19500;
    const char* ip = argc > 3 ? argv[3] : "127.0.0.1";
    const char* seed_hex = argc > 4 ? argv[4] : "00112233445566778899aabbccddeeff";

    uint8_t seed[32] = {0};
    size_t hexlen = strlen(seed_hex);
    for (size_t i = 0; i + 1 < hexlen && i/2 < 32; i += 2) {
        unsigned int v;
        sscanf(seed_hex + i, "%2x", &v);
        seed[i/2] = (uint8_t)v;
    }
    block seed_block = seed_from_bytes(seed);

    NetIO* io = new NetIO(party == ALICE ? nullptr : ip, port);
    NetIO* ios[1]; ios[0] = io;

    std::fprintf(stderr, "[ferret-test] party=%d port=%d seed_prefix=%02x%02x%02x%02x\n", party, port, seed[0],seed[1],seed[2],seed[3]);

    FerretCOT<NetIO> ferret(party, 1, ios, true, false, ferret_b13, "");

    if (party == ALICE) {
        PRG prg;
        block delta;
        prg.random_block(&delta);
        // make delta valid
        delta = delta & makeBlock(0xFFFFFFFFFFFFFFFFLL,0xFFFFFFFFFFFFFFFELL);
        delta = delta ^ makeBlock(0ULL, 0x1ULL);
        ferret.setup(delta, "", nullptr, seed_block);
    } else {
        ferret.setup("", nullptr, seed_block);
    }

    // small OT extension test
    const int64_t N = 128;
    block data[N];
    bool choices[N];
    memset(data, 0, sizeof(data));
    memset(choices, 0, sizeof(choices));
    if (party == BOB) {
        PRG prg; prg.random_bool(choices, N);
    }

    if (party == ALICE) {
        ferret.send_cot(data, N);
    } else {
        ferret.recv_cot(data, choices, N);
    }

    std::fprintf(stderr, "[ferret-test] OK party=%d N=%lld\n", party, (long long)N);
    delete io;
    return 0;
}
