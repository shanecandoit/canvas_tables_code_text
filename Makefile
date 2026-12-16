# Canvas Text Boxes - convenience targets wrapping cargo.
# Recipes must start with a TAB character (standard make requirement).

.PHONY: all build release run check clippy fmt test clean

all: fmt test clippy check build

## Build the debug binary, then start a release build in the background
build:
	cargo build
	@mkdir -p target
	@nohup cargo build --release </dev/null >target/release-build.log 2>&1 & \
		printf 'Release build started in background (PID %s); log: target/release-build.log\n' "$$!"

## Build the release binary in the foreground
release:
	cargo build --release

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
