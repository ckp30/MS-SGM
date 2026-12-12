.PHONY: all build build-stub build-emp test clean cpp-stub cpp-emp audit-disasm audit-o1 audit-failstop e2e-failstop install uninstall dist version setup-emp detect-emp

# Default: build Rust host with stubbed C++ bridge (no EMP deps required).
all: build-stub

PREFIX ?= /usr/local
DESTDIR ?=
BINDIR ?= $(PREFIX)/bin
DATADIR ?= $(PREFIX)/share/ms-sgm
VERSION := $(shell grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
ARCH := $(shell uname -m)
OS := $(shell uname -s | tr A-Z a-z)

build-stub:
	MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml
	MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-encoder/Cargo.toml

build-emp:
	MS_SGM_USE_EMP=1 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml
	MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-encoder/Cargo.toml

test:
	cargo test --manifest-path crates/ms-sgm-host/Cargo.toml
	cargo test --manifest-path crates/ms-sgm-encoder/Cargo.toml

cpp-stub:
	cmake -S cpp -B cpp/build -DMS_SGM_USE_EMP=OFF
	cmake --build cpp/build -j

cpp-emp:
	cmake -S cpp -B cpp/build -DMS_SGM_USE_EMP=ON
	cmake --build cpp/build -j

# Install EMP toolchain from vendored ./emp source (emp-tool, emp-ot, emp-ag2pc).
setup-emp:
	bash scripts/setup_emp.sh --prefix $(PREFIX)

detect-emp:
	bash scripts/detect_emp.sh

# Acceptance criterion #2: confirm zeroization instruction survives optimization.
audit-disasm: build-stub
	bash scripts/check_disasm.sh

# Acceptance criterion #1: O(1) memory footprint under massif.
audit-o1: build-stub
	bash scripts/check_o1_memory.sh

# Acceptance criterion #3: end-to-end fail-stop (bridge-level, no EMP/Rust needed).
audit-failstop e2e-failstop:
	bash scripts/run_failstop_e2e.sh

emp2pc-smoke:
	bash scripts/run_emp2pc_smoke.sh

ferret-smoke:
	bash scripts/run_ferret_seed_2pc.sh

ci-smoke:
	cargo test --manifest-path crates/ms-sgm-host/Cargo.toml
	cargo test --manifest-path crates/ms-sgm-encoder/Cargo.toml
	bash scripts/run_failstop_e2e.sh

version:
	@echo $(VERSION)

# Install binaries + runtime assets (circuits/docs/examples/config).
# Builds stub by default; run `make build-emp install` for EMP-linked binaries.
install:
	install -d $(DESTDIR)$(BINDIR) $(DESTDIR)$(DATADIR)/circuits $(DESTDIR)$(DATADIR)/scripts $(DESTDIR)$(DATADIR)/docs
	install -m 0755 target/release/ms-sgm-host $(DESTDIR)$(BINDIR)/ms-sgm-host
	install -m 0755 target/release/stream_driver $(DESTDIR)$(BINDIR)/stream_driver
	install -m 0755 target/release/ms-sgm-encode $(DESTDIR)$(BINDIR)/ms-sgm-encode
	install -m 0644 circuits/mem_guard_block.txt $(DESTDIR)$(DATADIR)/circuits/mem_guard_block.txt
	install -m 0644 README.md $(DESTDIR)$(DATADIR)/README.md
	# blueprint is local-only/sensitive; install only if present locally.
	[ ! -f blueprint-arsitektur-ms-sgm.md ] || install -m 0644 blueprint-arsitektur-ms-sgm.md $(DESTDIR)$(DATADIR)/blueprint-arsitektur-ms-sgm.md
	install -m 0644 docs/bytecode-format.md $(DESTDIR)$(DATADIR)/docs/bytecode-format.md
	install -m 0644 docs/adapter-contract.md $(DESTDIR)$(DATADIR)/docs/adapter-contract.md
	install -m 0755 scripts/detect_emp.sh $(DESTDIR)$(DATADIR)/scripts/detect_emp.sh
	@echo "Installed MS-SGM $(VERSION) to $(DESTDIR)$(PREFIX)"
	@echo "Set MS_SGM_CIRCUIT_PATH=$(DATADIR)/circuits/mem_guard_block.txt if running outside the repo."

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/ms-sgm-host $(DESTDIR)$(BINDIR)/stream_driver $(DESTDIR)$(BINDIR)/ms-sgm-encode
	rm -rf $(DESTDIR)$(DATADIR)
	@echo "Uninstalled MS-SGM from $(DESTDIR)$(PREFIX)"

# Create a release tarball (assumes binaries already built).
dist:
	@bash scripts/package.sh $(VERSION) $(OS) $(ARCH)

clean:
	cargo clean --manifest-path crates/ms-sgm-host/Cargo.toml
	cargo clean --manifest-path crates/ms-sgm-encoder/Cargo.toml
	rm -rf cpp/build dist
