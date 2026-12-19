# =============================================================================
# Selfware Dockerfile - Multi-stage CLI toolbox build
# =============================================================================
# Build: docker build -t selfware .
# Run:   docker run --rm -it selfware --help
# =============================================================================

# -----------------------------------------------------------------------------
# Stage 1: Builder
# -----------------------------------------------------------------------------
FROM docker.io/library/rust:1.95-bookworm AS builder

# Install build dependencies
# - libssl-dev: Required for reqwest/native-tls
# - pkg-config: Required for OpenSSL discovery
# - cmake: Required for libgit2
# - libdbus-1-dev: Required for xcap (screen capture) via libdbus-sys
# - libxcb*-dev: Required for xcap X11 screen capture on Linux
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    libssl-dev \
    cmake \
    libdbus-1-dev \
    libxcb1-dev \
    libxcb-randr0-dev \
    libxcb-shm0-dev \
    libxcb-composite0-dev \
    && rm -rf /var/lib/apt/lists/*

# Create a new empty project for dependency caching
WORKDIR /app

# Copy manifests and the package build script first for better layer caching.
# Omitting build.rs silently drops the git-SHA version metadata.
COPY Cargo.toml Cargo.lock build.rs ./
COPY crates/selfware-mobile/Cargo.toml ./crates/selfware-mobile/Cargo.toml
COPY crates/selfware-web/Cargo.toml ./crates/selfware-web/Cargo.toml

# Create dummy source files and directories to build dependencies
RUN mkdir -p src/bin crates/selfware-mobile/src crates/selfware-web/src system_tests experiments/context_select experiments/tool_verify benches tests/unit tests/integration && \
    echo "fn main() {}" > src/main.rs && \
    echo "// dummy lib" > src/lib.rs && \
    echo "fn main() {}" > crates/selfware-mobile/build.rs && \
    echo "// dummy mobile lib" > crates/selfware-mobile/src/lib.rs && \
    echo "// dummy web lib" > crates/selfware-web/src/lib.rs && \
    echo "fn main() {}" > src/bin/vlm_gen_fixtures.rs && \
    echo "fn main() {}" > src/bin/vlm_bench_run.rs && \
    echo "fn main() {}" > system_tests/computer_control_test.rs && \
    echo "fn main() {}" > experiments/context_select/main.rs && \
    echo "fn main() {}" > experiments/tool_verify/main.rs && \
    echo "fn main() {}" > benches/vlm_benchmark.rs && \
    echo "fn main() {}" > benches/subagent_harness.rs && \
    echo "fn main() {}" > benches/paste_input.rs && \
    echo "fn main() {}" > benches/orchestrator_lifecycle.rs && \
    echo "fn main() {}" > benches/native_engine.rs && \
    echo "fn main() {}" > tests/visual_e2e.rs && \
    echo "" > tests/unit/mod.rs && \
    echo "" > tests/integration/mod.rs

# Build dependencies only (this layer will be cached)
RUN cargo build --release --locked && rm -rf src benches tests system_tests experiments crates

# Copy the actual source code
COPY src ./src
COPY crates ./crates
# scripts/ is required at build time: src/tools/page_controller.rs embeds the
# Playwright bridge via `include_str!("../../scripts/playwright-bridge.js")`,
# so the file must be in the build context or `cargo build` fails.
COPY scripts ./scripts
COPY tests ./tests
COPY benches ./benches
COPY examples ./examples
COPY workflows ./workflows
COPY selfware.example.toml ./
COPY templates ./templates
COPY formal ./formal
COPY selfware-qa-schema.yaml ./selfware-qa-schema.yaml

# `.git` is intentionally outside the Docker context. CI and host build runners
# pass the source revision plus host dirty state and optional build-context
# SHA-256 explicitly so build.rs never disguises a dirty build context as a
# clean tagged SHA; local builds without args remain honest (`unknown`).
# Declare after the dependency layer so a new commit does not bust dep caching.
ARG SELFWARE_GIT_SHA=unknown
ARG SELFWARE_BUILD_CONTEXT_DIRTY=""
ARG SELFWARE_BUILD_CONTEXT_SHA256=""

# Touch source files to ensure cargo rebuilds with actual code
RUN touch src/main.rs src/lib.rs

# Build the release binary
RUN cargo build --release --locked --bin selfware

# Strip debug symbols for smaller binary
RUN strip /app/target/release/selfware

# -----------------------------------------------------------------------------
# Stage 2: Runtime
# -----------------------------------------------------------------------------
FROM docker.io/library/debian:bookworm-slim AS runtime

ARG SELFWARE_GIT_SHA=unknown
ARG SELFWARE_BUILD_CONTEXT_DIRTY=""
ARG SELFWARE_BUILD_CONTEXT_SHA256=""
LABEL org.opencontainers.image.revision="${SELFWARE_GIT_SHA}" \
      design.selfware.build.context.dirty="${SELFWARE_BUILD_CONTEXT_DIRTY}" \
      design.selfware.build.context.sha256="${SELFWARE_BUILD_CONTEXT_SHA256}"

# Install runtime dependencies
# - ca-certificates: Required for HTTPS connections
# - libssl3: Required for TLS/SSL
# - libgcc-s1: Required for Rust binaries
RUN apt-get update && apt-get upgrade -y && apt-get install -y --no-install-recommends \
    ca-certificates \
    libssl3 \
    libgcc-s1 \
    curl \
    libdbus-1-3 \
    libxcb1 \
    libxcb-randr0 \
    libxcb-shm0 \
    libxcb-composite0 \
    && rm -rf /var/lib/apt/lists/* \
    && apt-get clean

# Create non-root user for security
RUN groupadd --gid 1000 selfware && \
    useradd --uid 1000 --gid selfware --shell /bin/bash --create-home selfware

# Create necessary directories
RUN mkdir -p /home/selfware/.config/selfware && \
    mkdir -p /home/selfware/.local/share/selfware && \
    chown -R selfware:selfware /home/selfware

# Copy the binary from builder
COPY --from=builder /app/target/release/selfware /usr/local/bin/selfware

# Ensure binary is executable
RUN chmod +x /usr/local/bin/selfware

# Switch to non-root user
USER selfware
WORKDIR /home/selfware

# Set environment variables
ENV RUST_LOG=info
ENV HOME=/home/selfware

# Default entrypoint
ENTRYPOINT ["selfware"]
CMD ["--help"]
