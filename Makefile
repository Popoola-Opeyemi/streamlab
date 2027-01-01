.DEFAULT_GOAL := help

PYTHON ?= python3
NPM ?= npm
CARGO ?= cargo
BUN ?= bun
BENCH_ARGS ?=
E2E_ARGS ?=

.PHONY: help check-deps dev dev-api dev-ui frontend build build-backend build-frontend run \
        fixtures test test-rust test-frontend test-integration e2e-install test-e2e benchmark package clean

help:
	@echo 'make check-deps                 Check tool versions and missing dependencies'
	@echo 'make dev                        Start backend and Vite together'
	@echo 'make build / make run           Build and run the embedded production UI'
	@echo 'make test                       Run Rust and frontend tests'
	@echo 'make fixtures / test-integration  Generate synthetic videos or run RTSP tests'
	@echo 'make e2e-install / test-e2e     Install Playwright and Chrome or run browser tests'
	@echo 'make benchmark                  Measure 1/5/10/20 streams in copy and conversion modes'
	@echo 'make package                    Build a native release archive under dist/'

check-deps:
	./scripts/check-deps.sh

dev: frontend-deps
	$(CARGO) build -p streamlab-server
	@./target/debug/streamlab-server & pid=$$!; \
	trap 'kill -TERM $$pid 2>/dev/null || true; wait $$pid || true' EXIT; \
	trap 'exit 130' INT TERM; \
	cd frontend && $(BUN) run dev

dev-api:
	$(CARGO) run -p streamlab-server

.PHONY: frontend-deps
frontend-deps:
	cd frontend && $(BUN) install --frozen-lockfile

dev-ui: frontend-deps
	cd frontend && $(BUN) run dev

frontend: build-frontend
build-frontend: frontend-deps
	cd frontend && $(BUN) run build

build: build-frontend
	$(MAKE) build-backend

build-backend:
	$(CARGO) build --release -p streamlab-server

run:
	./target/release/streamlab-server

fixtures:
	./scripts/generate-fixtures.sh

test: test-rust test-frontend

test-rust:
	$(CARGO) test --workspace

test-frontend: frontend-deps
	cd frontend && $(BUN) run test

test-integration: fixtures
	$(PYTHON) tests/integration/run_integration.py

e2e-install:
	$(NPM) --prefix tests/e2e ci
	cd tests/e2e && $(NPM) exec -- playwright install chrome

test-e2e: fixtures
	$(NPM) --prefix tests/e2e test -- $(E2E_ARGS)

benchmark: fixtures
	$(PYTHON) scripts/benchmark.py $(BENCH_ARGS)

package:
	./scripts/package-release.sh

clean:
	$(CARGO) clean
	rm -rf frontend/dist tests/fixtures test-results dist
