# CSV adapter example (template)

This is the reference template for format adapters (`csv` feature).

## Semantic mode (domain-aware lowering)

```bash
cargo run -p ms-sgm-encoder --features csv --bin ms-sgm-encode -- \
  csv \
  --input examples/csv/transfer.csv \
  --schema examples/csv/transfer.schema.json \
  --mapping examples/csv/transfer.semantic.mapping.json \
  --mode semantic \
  --output /tmp/opencode/transfer.msgm \
  --batch-size 256
```

Outputs:
- `/tmp/opencode/transfer.msgm` (64KB block stream)
- `/tmp/opencode/transfer.manifest.json` (schema hash, input commitment, field order, domain policy)

## Circuit-input mode

Use a mapping with `mode: "circuit-input"` and an `input_layout` (circuit/n1/n2/n3).
The adapter packs selected fields into little-endian 16-bit `LOAD.arg0` words in order,
matching the runtime contract (`load_arg0_words_le_to_party_input_bits`).
