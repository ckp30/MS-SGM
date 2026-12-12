# Contoh Kasus Nyata: Transaksi Bank (MS-SGM)

Contoh ini mensimulasikan pemrosesan **transaksi transfer bank** melalui pipeline MS-SGM:
transaksi JSON -> di-encode menjadi blok bytecode 64KB (`.msgm`) -> diproses oleh engine
(dengan buffer 64KB dipakai ulang / O(1)).

> Catatan: ini contoh integrasi alur. Mode *malicious-secure* kriptografis nyata membutuhkan build EMP + sirkuit Bristol valid + 2 pihak.

## Skenario

File `transaction.json` berisi transaksi transfer:
- Pengirim: BUDI SANTOSO (014 / 011-223344-5)
- Penerima: SARI DEWI (009 / 998-877665-4)
- Nominal: IDR 2.500.000 + biaya 2.500
- Catatan: "Pembayaran invoice #INV-7781"
- `transaction_id`, `nonce`, `auth` (pin_hash/device_id) sebagai contoh field sensitif

Field sensitif inilah yang secara desain MS-SGM lindungi (kerahasiaan/integritas, fail-stop saat tampering).

## File

- `transaction.json` — data transaksi contoh
- `encode_transaction.py` — encoder JSON -> blok bytecode `.msgm`
- `transaction.msgm` — hasil encode (siap diproses)
- `run_bank_stub.sh` — jalankan demo mode stub (1 mesin)
- `run_bank_stub_seed.sh` — demo seed exchange OT end-to-end (2 proses lokal, stub)
- `run_bank_real_alice.sh` / `run_bank_real_bob.sh` — mode EMP 2PC nyata (2 pihak)

## 1) Encode transaksi

Opsi A — CLI encoder/adaptor (Rust, Layer 1):
```bash
cd /home/blackmask/Dokumen/computation/ms-sgm
cargo run --manifest-path crates/ms-sgm-encoder/Cargo.toml --bin ms-sgm-encode -- \
  bank-transfer --input examples/bank_transfer/transaction.json --output examples/bank_transfer/transaction.msgm
```

Opsi B — skrip Python contoh:
```bash
python3 examples/bank_transfer/encode_transaction.py \
  --input examples/bank_transfer/transaction.json \
  --output examples/bank_transfer/transaction.msgm
```

Output menunjukkan jumlah instruksi/blok (`.msgm`, 64KB per blok).

## 2) Jalankan demo (stub, paling cepat)

```bash
bash examples/bank_transfer/run_bank_stub.sh
```

## 3) Demo seed exchange end-to-end + proses transaksi (stub, 2 proses)

```bash
bash examples/bank_transfer/run_bank_stub_seed.sh
```

Cek log: ada `OT seed exchanged ...` dan bridge init `seed=present(32B)`.

## 4) Jalankan mode EMP nyata (2 pihak)

Prasyarat: EMP v0.3.x terpasang, build EMP, sirkuit Bristol valid (`circuits/mem_guard_block.txt`).

```bash
# build
MS_SGM_USE_EMP=1 EMP_PREFIX=$HOME/opt/emp cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml

# terminal ALICE (party 1)
bash examples/bank_transfer/run_bank_real_alice.sh examples/bank_transfer/transaction.msgm

# terminal BOB (party 2)
bash examples/bank_transfer/run_bank_real_bob.sh examples/bank_transfer/transaction.msgm
```

## Apa yang ditunjukkan contoh ini

- Data transaksi diserialisasi dan dipaketkan ke blok 64KB (format MS-SGM).
- Host memproses blok secara streaming dengan buffer tetap 64KB (O(1)).
- Dengan `--ot-seed-exchange`, seed sesi OT dipertukarkan sekali dan diteruskan ke bridge (end-to-end pipeline).
- Pada mode EMP nyata + sirkuit/mapping yang benar, evaluasi dilakukan dengan garbled circuit/malicious-secure; tampering memicu fail-stop.