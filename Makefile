RUST_SPACING = cargo run --quiet -p rust-spacing --
RUST_FILES = $(shell find crates tools -type f -name "*.rs")

.PHONY: format format-check

format:
	cargo fmt --all
	$(RUST_SPACING) --write $(RUST_FILES)
	npm --prefix frontend run format

format-check:
	cargo fmt --all -- --check
	$(RUST_SPACING) --check $(RUST_FILES)
	npm --prefix frontend run format:check
