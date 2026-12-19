# Contained agent runner — locked-down non-root container image.
# Debian 12 (bookworm-slim, glibc 2.36) supported base image with mandatory
# fail-closed SHA-256 verification of the staged selfware binary.
FROM docker.io/library/debian:bookworm-slim

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    ca-certificates curl \
    libxcb1 libxau6 libxdmcp6 libbsd0 libcap2 libdbus-1-3 \
    libgcrypt20 libgpg-error0 liblz4-1 liblzma5 libmd0 libsystemd0 zlib1g libzstd1 \
    && rm -rf /var/lib/apt/lists/*

ARG SELFWARE_BIN_FILE=selfware-bullseye
ARG SELFWARE_BIN_SHA256=""

COPY ${SELFWARE_BIN_FILE} /usr/local/bin/selfware
COPY selfware-contained.toml /etc/selfware/config.toml
ENV SELFWARE_CONFIG=/etc/selfware/config.toml
ENV TMPDIR=/tmp

RUN set -eu; \
    if [ -z "${SELFWARE_BIN_SHA256}" ]; then \
        echo "error: SELFWARE_BIN_SHA256 build-arg is required (expected 64-hex SHA-256 digest of staged selfware binary)" >&2; \
        exit 1; \
    fi; \
    if ! printf '%s\n' "${SELFWARE_BIN_SHA256}" | grep -Eq '^[0-9a-fA-F]{64}$'; then \
        echo "error: SELFWARE_BIN_SHA256 must be a 64-character hex SHA-256 digest" >&2; \
        exit 1; \
    fi; \
    lower_sha="$(printf '%s' "${SELFWARE_BIN_SHA256}" | tr '[:upper:]' '[:lower:]')"; \
    printf '%s  /usr/local/bin/selfware\n' "${lower_sha}" | sha256sum -c -; \
    chmod 0755 /usr/local/bin/selfware \
    && chmod 0644 /etc/selfware/config.toml \
    && useradd -m agent \
    && mkdir -p /work \
    && chown agent:agent /work \
    && chmod 0700 /work
USER agent
WORKDIR /work

# No host mounts by default, no privileges: run-contained.sh launches with
# --read-only, bounded --tmpfs /work:rw,noexec,nosuid,nodev,size=512m,mode=1777,
# --cap-drop ALL, --security-opt no-new-privileges, and a port-scoped egress-locked network.
ENTRYPOINT ["/usr/local/bin/selfware"]
CMD ["--help"]
