PACKAGE    := laputa-loc
NAME       := loc
TEST_TARGETS := --lib --tests
HOST       = $(shell rustc -vV | awk '/^host:/ {print $$2}')
TARGET     ?= $(subst -unknown-linux-gnu,-unknown-linux-musl,$(HOST))

RUSTYBENCH_DEFAULT := $(CURDIR)/.work/tools/bin/rustybench
RUSTYBENCH ?= "$(RUSTYBENCH_DEFAULT)"
KACHE_BIN_DIR ?= $(patsubst %/,%,$(dir $(shell command -v kache 2>/dev/null)))
KACHE_CACHE_DIR ?=
KACHE_DOCKER_ARGS := $(if $(KACHE_BIN_DIR),-v "$(KACHE_BIN_DIR)/kache:/usr/local/bin/kache:ro" -v "$(KACHE_BIN_DIR)/kache-engine:/usr/local/bin/kache-engine:ro" -e RUSTC_WRAPPER=kache) $(if $(KACHE_CACHE_DIR),-v "$(KACHE_CACHE_DIR):/kache" -e KACHE_CACHE_DIR=/kache --tmpfs /kache-runtime -e KACHE_RUNTIME_DIR=/kache-runtime)

.PHONY: build clean test test-ci check lint bench rustybench release verify-release install

build:
	cargo build

clean:
	@if test -L ./target || { test -e ./target && ! test -d ./target; }; then \
	  printf '%s\n' 'make clean: ./target must be a local build directory' >&2; exit 1; \
	fi
	rm -rf -- ./target

test:
	@mkdir -p .work/tmp
	@if test -n "$$LOC_CI_IMAGE"; then \
	  docker run --rm --init --platform "$$LOC_CI_PLATFORM" $(KACHE_DOCKER_ARGS) -e CI \
	    -v "$(CURDIR):/loc" -w /loc "$$LOC_CI_IMAGE" \
	    sh -ec 'CARGO_BUILD_WARNINGS=deny cargo check --workspace --all-targets; make test'; \
	elif test "$$LOC_CI_MODE" = macos; then \
	  TMPDIR="$(CURDIR)/.work/tmp" cargo test --workspace $(TEST_TARGETS) --no-fail-fast; \
	else \
	  TMPDIR="$(CURDIR)/.work/tmp" cargo test --quiet; \
	fi

test-ci:
	cargo test --quiet --profile release $(TEST_TARGETS)

check:
	@mkdir -p .work/tmp
	TMPDIR="$(CURDIR)/.work/tmp" CARGO_BUILD_WARNINGS=deny cargo check --all-targets
	TMPDIR="$(CURDIR)/.work/tmp" cargo test --quiet $(TEST_TARGETS)

lint:
	CARGO_BUILD_WARNINGS=deny cargo check --all-targets
	uvx ruff@0.17.3 check scripts

BENCH_ARGS = --tier $(or $(TIER),edit) $(foreach w,$(WORKLOAD),--name $(w)) $(foreach a,$(AREA),--area $(a)) $(foreach s,$(SKIP),--skip $(s)) $(if $(DRY_RUN),--dry-run,)

bench:
	$(PYTHON) -B tools/bench.py $(BENCH_ARGS)

bench-check:
	$(PYTHON) -B tools/bench.py $(BENCH_ARGS) --check

bench-list:
	$(PYTHON) -B tools/bench.py --list

bench-baseline: $(if $(RUSTYBENCH),$(if $(subst "$(RUSTYBENCH_DEFAULT)",,$(RUSTYBENCH)),,rustybench))
	@$(RUSTYBENCH) baseline --root "$(CURDIR)" --baseline "$(CURDIR)/benches/baseline.json" -- cargo bench --bench bench

rustybench:
	@mkdir -p "$(CURDIR)/.work/tmp" "$(CURDIR)/.work/tools"
	@if test ! -x "$(RUSTYBENCH_DEFAULT)"; then TMPDIR="$(CURDIR)/.work/tmp" cargo install rustybench --version 0.5.0 --locked --root "$(CURDIR)/.work/tools"; fi

release:
	cargo clean -p $(PACKAGE) --profile dist --target $(TARGET)
	cargo build --profile dist --locked --target $(TARGET) \
	  -Z build-std=std \
	  -Z build-std-features=optimize_for_size

verify-release:
	@test -f "target/$(TARGET)/dist/$(NAME)"
	@if echo "$(TARGET)" | grep -q -- '-linux-musl$$'; then \
		command -v readelf >/dev/null || { echo 'readelf is required for release verification'; exit 1; }; \
		file "target/$(TARGET)/dist/$(NAME)" | grep -Eq 'static-pie linked|statically linked' || { echo 'release is not statically linked'; exit 1; }; \
		file "target/$(TARGET)/dist/$(NAME)" | grep -q 'stripped' || { echo 'release is not stripped'; exit 1; }; \
		! readelf -l "target/$(TARGET)/dist/$(NAME)" | grep -q INTERP || { echo 'release has a dynamic ELF interpreter'; exit 1; }; \
		! readelf -d "target/$(TARGET)/dist/$(NAME)" | grep -q NEEDED || { echo 'release has dynamic dependencies'; exit 1; }; \
	else \
		echo "Skipping ELF checks for $(TARGET)"; \
	fi

install: release
	@set -eu; \
	  install_dir="$(HOME)/.local/bin"; \
	  mkdir -p "$$install_dir"; \
	  install -m 755 "target/$(TARGET)/dist/$(NAME)" "$$install_dir/$(NAME)"; \
	  if test "$$(uname -s)" = Darwin; then codesign -fs - "$$install_dir/$(NAME)"; fi

PYTHON ?= python3

.PHONY: mutants-selftest mutants-diff
mutants-selftest:
	$(PYTHON) -B -m unittest discover -s tools -p test_mutants_gate.py

mutants-diff: mutants-selftest
	$(PYTHON) -B tools/mutants_gate.py "$(or $(BASE),origin/master)"
