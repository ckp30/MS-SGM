# Examples — Uji MS-SGM

Direktori ini berisi contoh input dan skrip untuk menguji alur program.

## Isi

- `make_sample_bytecode.py` — generator file bytecode streaming (`.msgm`, format 64KB/blok).
- `sample_8blocks.msgm` — contoh input siap pakai (8 blok x 64KB).
- `run_stub_local.sh` — uji end-to-end fail-stop (mode stub, **bisa jalan sekarang**, tanpa Rust/EMP).
- `run_stub_stream.sh` — uji aliran bytecode lewat `stream_driver` (butuh Rust/cargo).
- `run_real_2pc_bob.sh` / `run_real_2pc_alice.sh` — template menjalankan 2 pihak untuk mode EMP nyata.
- `run_fault_injection_tcp.sh` — proxy flip-1-bit untuk uji injeksi pada jalur TCP (mode 2PC nyata).
- `protobuf_payment/` — **contoh aplikasi nyata**: pesan Protobuf (materialized JSON) -> adapter protobuf -> `.msgm` -> `stream_driver`.

## 1) Uji cepat (paling "nyata" yang bisa jalan tanpa dependensi berat)

Ini menjalankan alur end-to-end: init konteks -> proses blok 64KB -> injeksi fault -> MAC invalid -> **FAIL-STOP** -> buffer di-wipe.

```bash
bash examples/run_stub_local.sh
```

Yang dibuktikan: jalur fail-stop + wipe buffer bekerja (bukan kripto EMP nyata).

## 2) Generate sample bytecode

```bash
python3 examples/make_sample_bytecode.py --blocks 8 --instr-per-block 32 -o examples/sample_8blocks.msgm
# hasil: file .msgm berisi blok-blok 64KB (header MSGM + instruksi)
```

Format blok mengikuti `../docs/bytecode-format.md`.

## 3) Uji stream driver (mode stub, butuh Rust/cargo)

```bash
bash examples/run_stub_stream.sh
# atau manual:
cd ..
MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml
MS_SGM_PARTY=1 ./target/release/stream_driver --input examples/sample_8blocks.msgm
```

Untuk uji O(1) (buffer tetap 64KB saat beban besar):

```bash
MS_SGM_PARTY=1 ./target/release/stream_driver --blocks 100000
```

## 4) Uji "nyata" kriptografi (EMP malicious-secure, 2 pihak)

Ini butuh EMP (`emp-tool`, `emp-ot`, `emp-ag2pc`) + OpenSSL terpasang, sirkuit Bristol nyata, dan 2 proses/host.

Build:

```bash
cd ..
bash scripts/detect_emp.sh
MS_SGM_USE_EMP=1 EMP_PREFIX=/path/ke/emp make build-emp
```

Jalankan BOB (evaluator) dulu:

```bash
MS_SGM_PORT=9000 bash examples/run_real_2pc_bob.sh examples/sample_8blocks.msgm
```

Lalu ALICE (garbler) ke IP BOB:

```bash
MS_SGM_PEER_IP=<IP_BOB> MS_SGM_PORT=9000 bash examples/run_real_2pc_alice.sh examples/sample_8blocks.msgm
```

> Catatan: mode EMP nyata memerlukan sirkuit `circuits/mem_guard_block.txt` yang valid (saat ini placeholder) dan environment 2PC sesuai EMP.

## 5) Uji injeksi fault via TCP (mode 2PC/jaringan nyata)

```bash
bash examples/run_fault_injection_tcp.sh
```

Skrip menampilkan topologi dan perintah untuk menjalankan BOB + proxy + ALICE. Proxy (`tests/fault_proxy.py`) membalik 1 bit pada payload.

## Arti "nyata" di sini

- **Bisa dijalankan nyata sekarang (tanpa EMP):** alur fail-stop end-to-end, parsing/streaming bytecode 64KB, reuse buffer O(1).
- **Butuh lingkungan EMP nyata:** jaminan *malicious-secure* (WRK/OT/MAC kriptografis), eksekusi 2PC garbled circuit sebenarnya, dan audit constant-time/massif skala penuh.