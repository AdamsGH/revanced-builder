# revanced — build, install, dev tasks

bin := "/usr/local/bin/revanced"

# Build release binary and install to /usr/local/bin
install:
    cargo build --release
    sudo ln -sf "$(pwd)/target/release/revanced" {{bin}}

# Build only (no install)
build:
    cargo build --release

# Build and run TUI
run: install
    revanced

# Check — compile without producing binary
check:
    cargo check

# Lint
clippy:
    cargo clippy -- -D warnings

# Run all unit tests
test:
    cargo test

# Build Docker image (requires `revanced update` to fetch URLs first)
docker-build:
    revanced update

# Force-rebuild Docker image even if up to date
docker-rebuild:
    revanced update --force

# Show current status (image versions, ADB device, library)
status:
    revanced status

# Clean build artifacts
clean:
    cargo clean
