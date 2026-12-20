# Kubernetes Deployment

These manifests run Selfware (`0.9.23`) as a hardened long-lived CLI toolbox pod (`readOnlyRootFilesystem: true`, non-root UID `1000`, `ALL` Linux capabilities dropped, writable `emptyDir` mounts at `/home/selfware`, `/workspace`, and `/tmp`, and `selfware --version` `exec` readiness/liveness probes). Because the toolbox pod does not expose a network service port by default, there is no `Service` manifest.

## Quick Start (Local Cluster)

> **Image provenance & digest pinning:** Starting in `v0.9.23`, Selfware GitHub Releases distribute Sigstore-signed binary archives, SBOMs, and standalone installers (`https://github.com/architehc/selfware/releases/latest/download/install.sh` and `bash install.sh --version v0.9.23` — note that `/releases/latest/download/install.sh` only resolves when the latest published GitHub Release is `v0.9.23` or newer; before `v0.9.23` is published or on older tags, use `cargo install --locked selfware`, `scripts/install.sh --from-archive`, or build from source), and do **not** automatically push an unpinned public container image to `ghcr.io/architehc/selfware`. Build the image from the repository `Dockerfile` for local `kind` / `minikube` use, or push it to your own registry and pin an immutable `@sha256:<digest>` reference for production clusters (see below).

1. Build the `v0.9.23` toolbox image locally from `Dockerfile` and load it into your local cluster (`imagePullPolicy: IfNotPresent`):
   ```bash
   SW_SHORT_SHA="$(git rev-parse --short=12 HEAD)"
   SW_CTX_DIRTY="0"
   if [ -n "$(git status --porcelain --untracked-files=no)" ] || \
      [ -n "$(git status --porcelain --untracked-files=normal -- Cargo.toml Cargo.lock build.rs src crates formal templates scripts/playwright-bridge.js)" ]; then
     SW_CTX_DIRTY="1"
     SW_SHORT_SHA="${SW_SHORT_SHA}.dirty"
   fi
   SW_CTX_SHA256="$(git ls-files --cached --others --exclude-standard -- Cargo.toml Cargo.lock build.rs src crates formal templates scripts/playwright-bridge.js | LC_ALL=C sort -u | while IFS= read -r rel; do [ -f "$rel" ] && [ ! -L "$rel" ] || continue; printf '%s %s\n' "$(git hash-object -- "$rel")" "$rel"; done | (sha256sum 2>/dev/null || shasum -a 256) | awk '{print $1}')"
   docker build \
     --build-arg "SELFWARE_GIT_SHA=${SW_SHORT_SHA}" \
     --build-arg "SELFWARE_BUILD_CONTEXT_DIRTY=${SW_CTX_DIRTY}" \
     --build-arg "SELFWARE_BUILD_CONTEXT_SHA256=${SW_CTX_SHA256}" \
     -t ghcr.io/architehc/selfware:v0.9.23 .

   # For local clusters (kind / minikube):
   kind load docker-image ghcr.io/architehc/selfware:v0.9.23
   # or: minikube image load ghcr.io/architehc/selfware:v0.9.23
   ```

2. Create the namespace:
   ```bash
   kubectl apply -f k8s/namespace.yaml
   ```

3. Deploy the toolbox pod:
   ```bash
   kubectl apply -f k8s/deployment.yaml
   kubectl -n selfware rollout status deployment/selfware
   ```

4. Verify and use it:
   ```bash
   kubectl -n selfware get pods
   kubectl -n selfware exec -it deployment/selfware -- selfware doctor
   kubectl -n selfware exec -it deployment/selfware -- env \
     SELFWARE_ENDPOINT=http://<your-endpoint>/v1 \
     SELFWARE_MODEL=<your-model> \
     selfware chat
   ```

## Production Registry Build & Immutable Digest Pinning

For production Kubernetes clusters, never rely on a mutable tag alone — build from the release revision (`RELEASE_REF="v0.9.23"` once `v0.9.23` is published, or `HEAD` before the tag is cut), push to your organization's container registry, resolve the immutable SHA-256 manifest digest, and pin `image: <registry>/selfware:v0.9.23@sha256:<digest>` in `k8s/deployment.yaml` (or via Kustomize `images:`):

```bash
REGISTRY="registry.example.com/platform"
RELEASE_REF="$(git rev-parse --verify -q v0.9.23 >/dev/null && echo v0.9.23 || echo HEAD)"
SW_SHORT_SHA="$(git rev-parse --short=12 "${RELEASE_REF}")"
SW_CTX_DIRTY="0"
if [ -n "$(git status --porcelain --untracked-files=no)" ] || \
   [ -n "$(git status --porcelain --untracked-files=normal -- Cargo.toml Cargo.lock build.rs src crates formal templates scripts/playwright-bridge.js)" ]; then
  SW_CTX_DIRTY="1"
  SW_SHORT_SHA="${SW_SHORT_SHA}.dirty"
fi
SW_CTX_SHA256="$(git ls-files --cached --others --exclude-standard -- Cargo.toml Cargo.lock build.rs src crates formal templates scripts/playwright-bridge.js | LC_ALL=C sort -u | while IFS= read -r rel; do [ -f "$rel" ] && [ ! -L "$rel" ] || continue; printf '%s %s\n' "$(git hash-object -- "$rel")" "$rel"; done | (sha256sum 2>/dev/null || shasum -a 256) | awk '{print $1}')"

docker build \
  --build-arg "SELFWARE_GIT_SHA=${SW_SHORT_SHA}" \
  --build-arg "SELFWARE_BUILD_CONTEXT_DIRTY=${SW_CTX_DIRTY}" \
  --build-arg "SELFWARE_BUILD_CONTEXT_SHA256=${SW_CTX_SHA256}" \
  -t "${REGISTRY}/selfware:v0.9.23" .
docker push "${REGISTRY}/selfware:v0.9.23"

# Inspect the pushed manifest digest (`<registry>/selfware@sha256:<64-hex>`)
DIGEST="$(docker inspect --format='{{index .RepoDigests 0}}' "${REGISTRY}/selfware:v0.9.23" | cut -d@ -f2)"
echo "Pin in k8s/deployment.yaml -> image: ${REGISTRY}/selfware:v0.9.23@${DIGEST}"
```
