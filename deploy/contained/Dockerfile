# Contained agent runner — locked-down non-root container image.
# glibc 2.31 base matches the selfware-bullseye binary built by
# benchmarks/harbor/build-bullseye.sh.
FROM docker.io/library/debian:bullseye-slim

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    ca-certificates curl \
    libxcb1 libxau6 libxdmcp6 libbsd0 libcap2 libdbus-1-3 \
    libgcrypt20 libgpg-error0 liblz4-1 liblzma5 libmd0 libsystemd0 zlib1g libzstd1 \
    && rm -rf /var/lib/apt/lists/*

COPY selfware-bullseye /usr/local/bin/selfware
COPY selfware-contained.toml /etc/selfware/config.toml
ENV SELFWARE_CONFIG=/etc/selfware/config.toml
ENV TMPDIR=/tmp

RUN chmod 0755 /usr/local/bin/selfware \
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
