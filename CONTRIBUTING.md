# Contributing

Catatan singkat untuk kontribusi di repo ini.

## Yang perlu dijaga

- Jangan commit secret/credential/private key, atau dokumen arsitektur internal yang memang local-only.
- Jangan commit artefak build: `target/`, `cpp/build/`, `dist/`, `__pycache__/`.
- Jangan melemahkan validasi/fail-stop tanpa alasan dan bukti test.

## Setup dev

Butuh:
- Rust toolchain (stable)
- CMake + compiler C++20 (untuk bridge C++)
- Python 3 (untuk beberapa script/test)

Perintah yang biasa dipakai:

```bash
make test
make build-stub
bash scripts/run_failstop_e2e.sh
```

Untuk build EMP, siapkan toolchain EMP dulu (`scripts/setup_emp.sh` / `scripts/detect_emp.sh`) lalu build dengan `MS_SGM_USE_EMP=1`.

## Sebelum PR

- Jelaskan masalah, perubahan, dan dampak ke keamanan/perilaku runtime.
- Sertakan cara verifikasi (command/test).
- Pastikan tidak ada file lokal/sensitif ikut masuk.
