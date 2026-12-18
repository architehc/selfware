# Contained agent runner — locked-down endpoint

Runs `selfware` inside a locked-down container with egress restricted strictly to
the operator-specified `SELFWARE_ENDPOINT` host and TCP port. Built for running
against an external or uncensored OpenAI-compatible model endpoint safely.

## Prerequisites

- **Mandatory `SELFWARE_ENDPOINT` (fail-closed)**: You must set
  `SELFWARE_ENDPOINT=https://<allowed-host>[:<port>]/v1` (or `http://...`)
  explicitly before running `lockdown`, `run`, or `test-containment.sh`. No
  default endpoint or tunnel host is baked in; if `SELFWARE_ENDPOINT` is unset,
  execution fails closed immediately.
- **Docker-only verified firewall lockdown**: Verified IPv4 (`iptables`) and
  IPv6 (`ip6tables`) `DOCKER-USER` custom-chain egress containment requires
  rootful **Docker** on Linux with `sudo` access to `iptables`/`ip6tables`.
  Podman (both rootless `slirp4netns`/`pasta` and rootful `netavark`/CNI network
  stacks) does **not** traverse Docker's `DOCKER-USER` chain and is therefore
  explicitly refused by `lockdown` and `run` rather than claiming unverified
  firewall containment.
- **Prebuilt Linux binary for `build`**: `SELFWARE_BINARY` (defaults to
  `/home/rig/harbor-agents/dist/selfware-bullseye`).

## Containment (verified by `test-containment.sh`)

- **Egress**: dedicated Docker bridge `contained-egress` (`172.29.0.0/24`) +
  comment-tagged host `iptables` / `ip6tables` `DOCKER-USER` rules — only the
  resolved IPv4 `/32` addresses and exact TCP port of `SELFWARE_ENDPOINT` are
  accepted; all other IPv4 traffic from the bridge subnet (and all IPv6 traffic
  when IPv6 is enabled on the bridge) is dropped, and custom sub-chains
  preceding the drop rule are verified non-accepting before every `run`.
- **Privileges**: non-root `agent` user, `--cap-drop ALL`,
  `no-new-privileges`, `--read-only` rootfs, `noexec,nosuid,nodev` `/tmp`
  tmpfs, and `4g` memory / `2` CPU / `256` PIDs limits.
- **Filesystem**: no host mounts by default (`/work` is a bounded `512m`
  `noexec,nosuid,nodev` tmpfs unless `SELFWARE_CONTAINED_WORKDIR` names a
  validated non-symlink host subdirectory); `selfware`'s shipped container
  config restricts file access to `/work/**`.
- **Model-side**: `temperature = 0.0`; `SELFWARE_API_KEY` is only forwarded when
  `SELFWARE_FORWARD_API_KEY=1` is explicitly set (otherwise `unused`); execution
  runs in normal mode unless `SELFWARE_MODE=yolo` is explicitly requested.

## Usage

```bash
# 1. Build the container image (requires SELFWARE_BINARY or default bullseye binary)
deploy/contained/run-contained.sh build

# 2. Pin DOCKER-USER egress allowlist to SELFWARE_ENDPOINT (Docker-only; mandatory SELFWARE_ENDPOINT)
SUDO_PW=… SELFWARE_ENDPOINT=https://llm.example.com/v1 \
  deploy/contained/run-contained.sh lockdown

# 3. Run a contained task (verifies active DOCKER-USER lockdown first; fails closed if missing/unset)
SUDO_PW=… SELFWARE_ENDPOINT=https://llm.example.com/v1 \
  deploy/contained/run-contained.sh run "task"

# 4. Remove DOCKER-USER rules and tear down the containment bridge
SUDO_PW=… deploy/contained/run-contained.sh unlock
```

Test battery (12 checks, Docker-only, mandatory `SELFWARE_ENDPOINT`):

```bash
SUDO_PW=… SELFWARE_ENDPOINT=https://llm.example.com/v1 \
  deploy/contained/test-containment.sh
```

## Caveats

- **Docker-only firewall containment (Podman refused)**: Neither rootless nor
  rootful Podman traverses Docker's `DOCKER-USER` netfilter chain. `lockdown`
  and `run` refuse Podman runtimes so the runner never launches without verified
  host firewall egress enforcement.
- Tunnel endpoints (such as free ngrok tunnels) rotate IPs — re-run `lockdown`
  with `SELFWARE_ENDPOINT` if the endpoint stops answering (the allowlist pins
  the IPv4 A records resolved at `lockdown` time).
- If your endpoint terminates TLS at a third-party tunnel edge, the tunnel
  operator can observe traffic. Do not send secrets.
