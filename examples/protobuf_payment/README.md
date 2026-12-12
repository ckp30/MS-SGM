# Contoh Aplikasi: gRPC + Protobuf + MS-SGM (Payment Authorization)

Contoh **aplikasi nyata** yang mengirim pesan **Protobuf via gRPC** (HTTP/2,
binary protobuf wire) ke gateway, lalu gateway memprosesnya melalui pipeline
MS-SGM: adapter protobuf -> bytecode `.msgm` (64KB/blok) -> `stream_driver`
(buffer 64KB, O(1)) -> `PaymentReceipt` balik via gRPC.

Skenario: *Secure Payment Authorization Gateway*.

> Status: contoh end-to-end berjalan lokal. Adaptor MS-SGM protobuf v1 yang
> dipakai untuk encoding adalah `ms_sgm_encoder::adapters::protobuf` (schema-driven,
> materialized-JSON). Lapisan gRPC membawa pesan Protobuf biner sebagai kontrak
> aplikasi.

## Struktur

```text
examples/protobuf_payment/
├── app.py                          # Aplikasi utama (server gRPC + client gRPC in-process)
├── server.py                       # Server gRPC standalone
├── client.py                       # Client gRPC standalone
├── grpc_lite.py                    # Transport gRPC/HTTP2 minimal (stdlib, demo)
├── proto_codec.py                  # Codec protobuf biner (wire format) untuk message demo
├── payment.proto                   # Definisi Protobuf + gRPC service (kanonik)
├── payment.schema.json             # Schema proto-like untuk adapter MS-SGM v1
├── payment.circuit.mapping.json    # Mapping circuit-input (STABLE)
├── payment.semantic.mapping.json   # Mapping semantic (EXPERIMENTAL)
├── payment_request.json            # Contoh pesan
├── run_demo.sh                     # One-command demo
└── README.md
```

## Service gRPC (payment.proto)

- Service: `msgm.demo.PaymentAuthorization`
- Method: `Authorize(PaymentRequest) returns (PaymentReceipt)`
- Transport: gRPC/HTTP2
- Payload: protobuf binary (wire format)

## Alur

1. Client mengirim `PaymentRequest` (protobuf biner) via gRPC.
2. Server decode protobuf, materialize JSON, lalu encode lewat adapter protobuf MS-SGM.
3. Encoder menghasilkan `payment.msgm` + `payment.manifest.json`.
4. `stream_driver` memproses `.msgm` (buffer tetap 64KB, O(1)).
5. Server mengembalikan `PaymentReceipt` via gRPC.

## Jalankan (cara cepat)

```bash
bash examples/protobuf_payment/run_demo.sh
```

## Jalankan manual

```bash
cargo build -p ms-sgm-encoder --features protobuf --bin ms-sgm-encode
cargo build --manifest-path crates/ms-sgm-host/Cargo.toml --release --bin stream_driver

# aplikasi (server+client gRPC in-process)
python3 examples/protobuf_payment/app.py --port 50051

# atau server + client terpisah
python3 examples/protobuf_payment/server.py --port 50051
python3 examples/protobuf_payment/client.py --port 50051 --amount 9900000
```

## Catatan

- `grpc_lite.py` adalah transport demo minimal (HTTP/2 unary) tanpa dependency eksternal agar bisa jalan di lingkungan terbatas; definisi service tetap standar gRPC/protobuf (`payment.proto`).
- `circuit-input` adalah mode kontrak runtime stabil; `semantic` eksperimental (lihat `docs/adapter-contract.md`).
- Backend engine default adalah stub (demo alur/plumbing), bukan jaminan malicious-secure.
