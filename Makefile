# Canvas Text Boxes - convenience targets wrapping cargo.
# Recipes must start with a TAB character (standard make requirement).

.PHONY: build run check clippy fmt test clean

all: fmt test clippy check build

## Build the app (debug binary in target/debug/)
build:
	cargo build && cargo build --release & 2>&1 >/dev/null

## Build and launch the app window
run:
	cargo run

## Type-check without producing a binary
check:
	cargo check

## Lint with clippy
clippy:
	cargo clippy --all-targets

## Format the code
fmt:
	cargo fmt

## Run tests
test:
	cargo test

## Remove target/ build artifacts
clean:
	cargo clean
