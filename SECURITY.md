# Security Policy

## Laporkan kerentanan

Jangan buka issue publik untuk laporan kerentanan.

Kirim laporan secara privat ke maintainer/owner repo dengan info seperlunya:
- komponen/file yang terdampak
- dampak dan skenario
- langkah reproduksi / PoC minimal
- saran mitigasi (kalau ada)

## Catatan scope

- Mode `stub` (`MS_SGM_USE_EMP=0`) hanya untuk pengembangan/plumbing, **bukan** implementasi malicious-secure.
- Klaim keamanan produksi hanya relevan untuk build EMP yang tervalidasi dan konfigurasi deployment yang benar.
- Jangan publikasikan secret, private key, credential, atau dokumen arsitektur internal yang ditandai local-only.
