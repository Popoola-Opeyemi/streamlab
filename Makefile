.DEFAULT_GOAL := help

PYTHON ?= python3
NPM ?= npm
CARGO ?= cargo
BENCH_ARGS ?=
E2E_ARGS ?=

.PHONY: help dev-api dev-ui frontend build run fixtures test-integration e2e-install test-e2e benchmark package

help:
	@echo 'make dev-api and make dev-ui  Start the dev backend and Vite in separate terminals'
	@echo 'make build / make run        Build and run the embedded production UI'
	@echo 'make fixtures                Generate synthetic video files for tests'
	@echo 'make test-integration        Run the native RTSP integration suite'
	@echo 'make e2e-install             Install Playwright and Google Chrome'
	@echo 'make test-e2e                Run browser acceptance against a release build'
	@echo 'make benchmark               Measure 1/5/10/20 streams in copy and conversion modes'
	@echo 'make package                 Build a native release archive under target/packages'

dev-api:
	$(CARGO) run -p streamlab-server

dev-ui:
	$(NPM) --prefix frontend ci
	$(NPM) --prefix frontend run dev

frontend:
	$(NPM) --prefix frontend ci
	$(NPM) --prefix frontend run build

build: frontend
	$(CARGO) build --release -p streamlab-server

run:
	./target/release/streamlab-server

fixtures:
	./scripts/generate-fixtures.sh

test-integration: fixtures
	$(PYTHON) tests/integration/run_integration.py

e2e-install:
	$(NPM) --prefix tests/e2e ci
	cd tests/e2e && $(NPM) exec -- playwright install chrome

test-e2e: fixtures
	$(NPM) --prefix tests/e2e test -- $(E2E_ARGS)

benchmark: fixtures
	$(PYTHON) scripts/benchmark.py $(BENCH_ARGS)

package: build
	./scripts/package-release.sh
