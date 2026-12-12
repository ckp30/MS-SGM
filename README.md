# MS-SGM v1.0 — Malicious-Secure Streaming Garbled Memory

## Apa itu MS-SGM?

**MS-SGM (Malicious-Secure Streaming Garbled Memory)** adalah runtime/kerangka untuk memproses data sensitif secara *streaming* dengan model *malicious-secure* (fail-stop saat terdeteksi manipulasi). Evaluasi dilakukan per blok bytecode tetap **64KB**, jadi jejak memori kerja dijaga konstan (**O(1)**) tanpa memuat seluruh sirkuit/state ke RAM.

## Fungsi MS-SGM ini

- **Encoder/adaptor (`ms-sgm-encoder`)**: mengubah input (raw bytes, CSV, SQL result, Protobuf JSON, Avro JSON, dll.) menjadi bytecode `.msgm`.
- **Host runtime (`ms-sgm-host`)**: membaca dan mengeksekusi stream `.msgm` secara O(1), mengelola buffer 64KB, fail-stop, transport, dan HAL.
- **Bridge C++ (`cpp/`)**: penghubung ke backend kripto EMP (mode nyata) atau stub (mode pengembangan).
- **Script/tooling**: build, install, packaging, audit (disasm/O(1)/fail-stop), dan contoh pemakaian.

## Tujuan

- Menjaga pemrosesan tetap O(1) untuk data/stream besar.
- Memakai kontrak runtime yang sama untuk mode `stub` (dev) dan mode EMP (backend kripto nyata).
- Menyediakan jalur adaptor dari format data umum ke bytecode `.msgm`.
- Menyertakan harness/audit dasar untuk fail-stop, zeroization, dan jejak memori.

Kode ini masih berupa kerangka (skeleton) untuk spesifikasi `ARC-MSSGM-2026-001`.
Dokumen blueprint arsitektur disimpan lokal (tidak di-commit ke Git) sebagai `blueprint-arsitektur-ms-sgm.md` bila ada di workspace.

> **Peringatan keamanan:** backend `stub` (`MS_SGM_USE_EMP=0`) hanya untuk plumbing/pengembangan lokal dan **bukan** implementasi malicious-secure. Jangan gunakan artefak stub untuk data produksi.

## Status adaptor format (v1)

- `circuit-input` = **STABLE** (kontrak runtime v1: `LOAD.arg0` words -> bit input sirkuit).
- `semantic` = **EXPERIMENTAL** (lowering-level; IR v1 belum membawa operand lhs/rhs eksplisit untuk compare multi-word).
- Lihat `docs/adapter-contract.md` untuk keputusan kontrak dan syarat promosi `semantic` ke executable.

Implementasi saat ini: CSV (lengkap), SQL result-set v1 (lengkap), Protobuf v1 materialized-JSON (lengkap), Avro v1 materialized-JSON (lengkap, dependency-free).

## Isi repo (ringkas)

```text
.
├── README.md
├── LICENSE / SECURITY.md / CONTRIBUTING.md / CHANGELOG.md
├── Cargo.toml / Cargo.lock / rust-toolchain.toml
├── Makefile
├── config.example.env
├── Dockerfile.stub / Dockerfile.emp
├── docs/
│   ├── bytecode-format.md
│   └── adapter-contract.md
├── circuits/
│   └── mem_guard_block.txt
├── crates/
│   ├── ms-sgm-host/                 # Host Rust (runtime/FFI/transport/HAL/executor)
│   │   ├── src/{main.rs,lib.rs,bytecode.rs,memory.rs,engine.rs,executor.rs,ffi.rs,transport.rs,hal.rs,io_map.rs,silent_ot.rs}
│   │   └── src/bin/stream_driver.rs
│   └── ms-sgm-encoder/              # Encoder/adaptor data -> .msgm
│       ├── src/{lib.rs,bin/ms_sgm_encode.rs,adapters/*,block.rs,ir.rs,planner.rs,validate.rs,wire.rs,writer.rs}
│       └── tests/{golden_adapters.rs,fixtures/*}
├── cpp/                             # Jembatan C++20 (EMP/stub bridge)
│   ├── CMakeLists.txt
│   ├── include/ms_sgm_bridge.h
│   └── src/ms_sgm_bridge.cpp
├── examples/                        # Contoh CSV/SQL/Protobuf/Avro/bank-transfer/mem-guard
├── scripts/                         # Build/install/setup/audit/fail-stop helpers
├── tests/                           # Harness fail-stop/fault proxy/dudect
├── emp/                             # Vendored EMP source (emp-tool, emp-ot, emp-ag2pc)
└── blueprint-arsitektur-ms-sgm.md   # LOCAL-ONLY (tidak di-commit ke Git)
```

## Pemetaan ke spesifikasi

| Layer (Spek) | Komponen | Lokasi |
|---|---|---|
| 1. Frontend / Kompilasi | Format bytecode 64KB, domain switching GC/SS, batching, adaptor/encoder | `docs/bytecode-format.md`, `crates/ms-sgm-encoder/`, `crates/ms-sgm-host/src/bytecode.rs` |
| 2. Memori & register | `StreamingWireBuffer` 64KB, align 64B, wipe + barrier | `crates/ms-sgm-host/src/memory.rs` |
| 3. Crypto engine | WRK/ag2pc + OT/Silent OT hook, fail-stop batch MAC | `cpp/src/ms_sgm_bridge.cpp`, `crates/ms-sgm-host/src/engine.rs` |
| 4. Transport & HAL | TCP/io_uring (Linux feature), deteksi AES-NI/PMULL/TEE | `crates/ms-sgm-host/src/transport.rs`, `crates/ms-sgm-host/src/hal.rs` |

## Platform support (ringkas)

- **Didukung/ditargetkan utama:** Linux (x86_64). Mode `transport-uring` tersedia sebagai fitur Linux.
- **Windows native:** belum first-class (script install/build saat ini Bash/Unix; EMP toolchain umumnya Linux/Unix).
- **Opsi Windows saat ini:** WSL2 (disarankan) atau Docker (`Dockerfile.stub`).

## Build

### Mode stub (tanpa dependensi EMP, untuk pengembangan lokal)

```bash
make build-stub        # build host + encoder (release)
make test              # test host + encoder
make cpp-stub          # butuh cmake+g++
```

### Mode EMP nyata (sesuaikan layout mesin target)

Setup EMP dari source vendored (`emp/emp-tool`, `emp/emp-ot`, `emp/emp-ag2pc`):

```bash
# install deps OS dulu (contoh Ubuntu): libssl-dev libgmp-dev cmake build-essential
make setup-emp PREFIX=/usr/local
# atau:
bash scripts/setup_emp.sh --prefix /usr/local
# bisa juga lewat installer:
bash scripts/install.sh --setup-emp --emp-prefix /usr/local
```

Deteksi otomatis:

```bash
bash scripts/detect_emp.sh
# atau: make detect-emp
```

Contoh build dengan prefix EMP:

```bash
# CMake
cmake -S cpp -B cpp/build -DMS_SGM_USE_EMP=ON -DEMP_PREFIX=/opt/emp
cmake --build cpp/build -j

# Cargo (host + bridge; encoder tetap bisa dibangun stub/non-EMP)
MS_SGM_USE_EMP=1 EMP_PREFIX=/opt/emp cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml
cargo build --release --manifest-path crates/ms-sgm-encoder/Cargo.toml
```

Variabel layout yang didukung (CMake / `build.rs`):

- `EMP_PREFIX` — root instalasi (`include/`, `lib/` atau `lib64/`).
- `EMP_INCLUDE_DIR` / `EMP_LIB_DIR` — override path spesifik.
- `EMP_EXTRA_LIBS` (Cargo build.rs) — daftar lib tambahan dipisah `;`/`,`/spasi (mis. `relic`).
- `MS_SGM_ENABLE_VAES512=1` — aktifkan VAES/AVX-512 (x86_64).

> Catatan: nama/link library EMP dapat berbeda antar distro/layout. Jika link gagal, set `EMP_LIB_DIR`/`EMP_EXTRA_LIBS` atau sesuaikan target link di `cpp/CMakeLists.txt`.

## Quickstart

### 1) Jalankan host/stream driver (stub)

```bash
# Demo 1 blok (stub)
MS_SGM_PARTY=1 MS_SGM_PORT=9000 ./target/release/ms-sgm-host

# Driver streaming O(1) (generate N blok, buffer tetap 64KB)
MS_SGM_PARTY=1 ./target/release/stream_driver --blocks 100000

# Baca stream bytecode dari file/stdin
./target/release/stream_driver --input blocks.msgm
cat blocks.msgm | ./target/release/stream_driver --stdin
```

### 2) Encode data ke `.msgm` (encoder/adaptor)

```bash
# CSV -> semantic (contoh; mode semantic masih EXPERIMENTAL)
./target/release/ms-sgm-encode csv \
  --input examples/csv/transfer.csv \
  --schema examples/csv/transfer.schema.json \
  --mapping examples/csv/transfer.semantic.mapping.json \
  --mode semantic \
  --output /tmp/transfer_semantic.msgm

# Protobuf -> circuit-input (STABLE path)
./target/release/ms-sgm-encode protobuf \
  --input examples/protobuf_payment/payment_request.json \
  --schema examples/protobuf_payment/payment.schema.json \
  --mapping examples/protobuf_payment/payment.circuit.mapping.json \
  --mode circuit-input \
  --output /tmp/payment_circuit.msgm

# Bank transfer JSON -> .msgm
./target/release/ms-sgm-encode bank-transfer \
  --input examples/bank_transfer/transaction.json \
  --output /tmp/tx.msgm

# Raw bytes -> .msgm
./target/release/ms-sgm-encode raw --input README.md --output /tmp/readme.msgm
```

Lihat juga: `examples/README.md`, `examples/csv/`, `examples/protobuf_payment/`, `examples/avro_payment/`, `examples/bank_transfer/`.

## Distribusi / Install

### Install dari source (lokal)

Default (dari 0, otomatis build stub + install):

```bash
bash scripts/install.sh --user                 # install ke ~/.local
# atau:
sudo bash scripts/install.sh --prefix /usr/local
```

Opsi yang tetap didukung:

```bash
bash scripts/install.sh --user --mode stub          # default
bash scripts/install.sh --user --mode emp            # auto setup EMP + build EMP host
bash scripts/install.sh --user --setup-emp --emp-prefix ~/.local/emp
bash scripts/install.sh --from-dist ./ms-sgm-<ver>-... --user
```

Binary yang dipasang: `ms-sgm-host`, `stream_driver`, `ms-sgm-encode`.
Aset runtime: `share/ms-sgm/circuits/mem_guard_block.txt`.

Jika menjalankan di luar repo, set path sirkuit:

```bash
export MS_SGM_CIRCUIT_PATH="$HOME/.local/share/ms-sgm/circuits/mem_guard_block.txt"
```

### Tarball rilis

```bash
make build-stub
make dist   # menghasilkan dist/ms-sgm-<ver>-<os>-<arch>-stub.tar.gz + sha256
```

Install dari tarball hasil ekstrak:

```bash
bash scripts/install.sh --from-dist ./ms-sgm-<ver>-linux-x86_64-stub --user
```

### Installer release (one-liner, download asset rilis)

Jika release asset GitHub sudah dipublikasikan (nama asset sesuai `scripts/package.sh`), gunakan:

```bash
curl -fsSL https://raw.githubusercontent.com/<owner>/<repo>/master/scripts/install-release.sh | bash -s -- --repo <owner>/<repo> --user
```

Contoh versi tertentu:

```bash
bash scripts/install-release.sh --repo <owner>/<repo> --version v0.1.0 --mode stub --user
```

Script ini memverifikasi SHA256 checksum secara default (`--no-verify` hanya untuk kasus khusus).

### Cargo install (mode stub)

```bash
cargo install --path crates/ms-sgm-host
cargo install --path crates/ms-sgm-encoder
```

Untuk mode EMP, set env saat build (`MS_SGM_USE_EMP=1 EMP_PREFIX=...`) sesuai layout EMP target.

### Container (stub/dev)

```bash
docker build -f Dockerfile.stub -t ms-sgm:stub .
docker run --rm ms-sgm:stub --version
```

Template build EMP tersedia di `Dockerfile.emp` (perlu EMP toolchain).

## Konfigurasi runtime

Lihat `config.example.env` untuk variabel `MS_SGM_PARTY/PORT/PEER_IP`, OT seed exchange, transport, dan `MS_SGM_CIRCUIT_PATH`.

## Verifikasi (Acceptance Criteria / smoke)

Quick checks:

```bash
make test
make ci-smoke
```

Audit / harness:

```bash
make audit-disasm   # #2: objdump memastikan vpxor/eor tidak teroptimasi
make audit-o1       # #1: massif (gunakan stream_driver untuk beban besar)

# #3: fail-stop end-to-end (bridge-level, bisa jalan tanpa Rust/EMP)
bash scripts/run_failstop_e2e.sh

# #3 (rencana full TCP 2-party + proxy bit-flip):
bash scripts/fault_injection_test.sh

# #4: panduan constant-time/dudect (butuh backend EMP nyata)
# lihat scripts/constant_time_audit.md
```

Contoh bukti fail-stop (stub harness, terverifikasi):

```text
MS_SGM_INJECT_FAULT_AT_BLOCK=3 /tmp/ms-sgm-failstop 10
[harness] FAIL-STOP at block 3 (rc=-2 mac_valid=0)
[harness] detect latency: ~0.001 ms, wipe latency: ~0.01 ms
[harness] buffer zeroed after fail-stop: YES
```

## Keamanan & governance

- Kebijakan keamanan: `SECURITY.md`
- Kontribusi: `CONTRIBUTING.md`
- Lisensi: `LICENSE` (saat ini proprietary / all rights reserved; lihat juga metadata Cargo)
- Changelog: `CHANGELOG.md`

Catatan penting:
- Backend **stub** (`MS_SGM_USE_EMP` tidak diset) **bukan** implementasi aman; hanya untuk plumbing/pengujian alur.
- Hook `MS_SGM_INJECT_FAULT_AT_BLOCK` hanya untuk uji fail-stop (jangan aktifkan di produksi).
- Jaminan *malicious-secure*, *constant-time*, dan *fail-stop* nyata hanya berlaku pada build EMP + konfigurasi TEE/jaringan yang sesuai spesifikasi.
- Jangan publikasikan secret/credential atau dokumen arsitektur internal yang ditandai local-only.
