# Kubernetes Deployment

These manifests run Selfware (`0.9.22`) as a hardened long-lived CLI toolbox pod (`readOnlyRootFilesystem: true`, non-root UID `1000`, `ALL` Linux capabilities dropped, writable `emptyDir` mounts at `/home/selfware`, `/workspace`, and `/tmp`, and `selfware --version` `exec` readiness/liveness probes). Because the toolbox pod does not expose a network service port by default, there is no `Service` manifest.

## Quick Start

1. Build (or pull) the `v0.9.22` toolbox image and load it into your cluster if running locally (`imagePullPolicy: IfNotPresent`):
   ```bash
   docker build -t ghcr.io/architehc/selfware:v0.9.22 .

   # For local clusters (kind / minikube):
   kind load docker-image ghcr.io/architehc/selfware:v0.9.22
   # or: minikube image load ghcr.io/architehc/selfware:v0.9.22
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
