.PHONY: format format-check

format:
	cargo fmt --all
	npm --prefix frontend run format

format-check:
	cargo fmt --all -- --check
	npm --prefix frontend run format:check
