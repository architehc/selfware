import importlib.util
import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
import urllib.request
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parents[2]
E2E_SCRIPT = REPO_ROOT / "tests" / "docker_cli_e2e.py"
DOCKERFILE_MATRIX = REPO_ROOT / "tests" / "Dockerfile.os-matrix"
RUNNER_SCRIPT = REPO_ROOT / "tests" / "run_docker_os_matrix.sh"
CONTAINER_RUNTIME_SH = REPO_ROOT / "scripts" / "container_runtime.sh"

sys.path.insert(0, str(REPO_ROOT / "scripts"))
from boundary_lab import runtime_cli  # noqa: E402


def _load_e2e_module():
    spec = importlib.util.spec_from_file_location("docker_cli_e2e", E2E_SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules["docker_cli_e2e"] = mod
    spec.loader.exec_module(mod)
    return mod


e2e = _load_e2e_module()


class DockerOsMatrixHarnessTests(unittest.TestCase):
    def test_parse_os_release_handles_all_four_distro_formats(self) -> None:
        samples = {
            "debian": 'PRETTY_NAME="Debian GNU/Linux 12 (bookworm)"\nID=debian\nVERSION_ID="12"\n',
            "ubuntu": 'NAME="Ubuntu"\nID=ubuntu\nVERSION_ID="24.04"\n',
            "fedora": 'NAME="Fedora Linux"\nID=fedora\nVERSION_ID=41\n',
            "alpine": 'NAME="Alpine Linux"\nID=alpine\nVERSION_ID=3.21.0\n',
        }
        with tempfile.TemporaryDirectory() as tmp:
            for expected_id, content in samples.items():
                p = Path(tmp) / f"os-release-{expected_id}"
                p.write_text(content, encoding="utf-8")
                parsed = e2e.parse_os_release(p)
                self.assertEqual(parsed["ID"], expected_id)
                self.assertTrue(parsed["VERSION_ID"])

    def test_strip_ansi_preserves_prompt_and_removes_escape_codes(self) -> None:
        raw = "\x1b[36m🦊 Selfware\x1b[0m \x1b[33m[YOLO]\x1b[0m\r\n\x1b[6n❯ hello"
        cleaned = e2e.strip_ansi(raw)
        self.assertIn("Selfware [YOLO]", cleaned)
        self.assertIn("❯ hello", cleaned)
        self.assertNotIn("\x1b", cleaned)

    def test_hermetic_mock_openai_server_write_and_secret_canary_audit(self) -> None:
        server = e2e.HermeticMockOpenAIServer(expected_proof_text="proof-alpine")
        server.start()
        try:
            # 1. /v1/models
            with urllib.request.urlopen(f"{server.endpoint_v1}/models", timeout=5) as r:
                models = json.loads(r.read().decode("utf-8"))
            self.assertEqual(models["data"][0]["id"], e2e.MODEL_ID)

            def post_chat(payload):
                req = urllib.request.Request(
                    f"{server.endpoint_v1}/chat/completions",
                    data=json.dumps(payload).encode("utf-8"),
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(req, timeout=5) as resp:
                    return resp.read().decode("utf-8")

            tools_stub = [{"type": "function", "function": {"name": "file_write"}}]

            # 2. [SCENARIO:WRITE_PROOF] turn 1 -> file_read, turn 2 -> file_write, turn 3 -> text
            r1 = json.loads(
                post_chat(
                    {
                        "model": e2e.MODEL_ID,
                        "stream": False,
                        "tools": tools_stub,
                        "messages": [
                            {"role": "user", "content": "[SCENARIO:WRITE_PROOF] go"}
                        ],
                    }
                )
            )
            tc1 = r1["choices"][0]["message"]["tool_calls"][0]["function"]
            self.assertEqual(tc1["name"], "file_read")

            r2 = json.loads(
                post_chat(
                    {
                        "model": e2e.MODEL_ID,
                        "stream": False,
                        "tools": tools_stub,
                        "messages": [
                            {"role": "user", "content": "[SCENARIO:WRITE_PROOF] go"},
                            {"role": "tool", "tool_call_id": "call_read_os_proof_0", "content": "seed"},
                            {"role": "user", "content": "ledger tail [SCENARIO:WRITE_PROOF]"},
                        ],
                    }
                )
            )
            tc2 = r2["choices"][0]["message"]["tool_calls"][0]["function"]
            self.assertEqual(tc2["name"], "file_write")
            self.assertEqual(json.loads(tc2["arguments"])["content"], "proof-alpine")

            # 3. Verify secret canary detector trips if canary ever reaches the wire
            self.assertFalse(server.state.secret_leaked_to_wire)
            post_chat(
                {
                    "model": e2e.MODEL_ID,
                    "stream": False,
                    "messages": [
                        {
                            "role": "user",
                            "content": f"[SCENARIO:CHAT_PING] {e2e.SECRET_CANARY}",
                        }
                    ],
                }
            )
            self.assertTrue(server.state.secret_leaked_to_wire)
        finally:
            server.stop()

    def test_dockerfile_and_runner_define_all_four_os_targets(self) -> None:
        dockerfile_text = DOCKERFILE_MATRIX.read_text(encoding="utf-8")
        runner_text = RUNNER_SCRIPT.read_text(encoding="utf-8")
        for target, libc in (
            ("debian-12", "glibc"),
            ("ubuntu-24.04", "glibc"),
            ("fedora-41", "glibc"),
            ("alpine-3.21", "musl"),
        ):
            self.assertIn(f"AS {target}", dockerfile_text)
            self.assertIn(f"SELFWARE_EXPECTED_LIBC={libc}", dockerfile_text)
            self.assertIn(target, runner_text)
        # Ensure runner uses shared runtime detection, cleans ephemeral images, and caps build cache
        helper_text = CONTAINER_RUNTIME_SH.read_text(encoding="utf-8")
        self.assertIn("scripts/container_runtime.sh", runner_text)
        self.assertIn("detect_container_runtime", runner_text)
        self.assertIn('"$CONTAINER_RUNTIME" image rm -f "$image_tag"', runner_text)
        self.assertIn('container_prune_build_cache "$CONTAINER_RUNTIME" "$DOCKER_CACHE_CAP"', runner_text)
        self.assertIn('builder prune -f --reserved-space "$cap"', helper_text)
        self.assertIn('builder prune -f --keep-storage "$cap"', helper_text)
        self.assertIn('"$rt" builder prune -f', helper_text)

    def test_container_runtime_helper_falls_back_from_dead_docker_to_podman_and_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bin_dir = Path(tmp) / "bin"
            bin_dir.mkdir()
            docker_stub = bin_dir / "docker"
            docker_stub.write_text("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'Docker version 29.0'; exit 0; fi\nexit 1\n")
            docker_stub.chmod(docker_stub.stat().st_mode | stat.S_IXUSR)
            podman_stub = bin_dir / "podman"
            podman_stub.write_text("#!/bin/sh\nif [ \"$1\" = \"info\" ]; then exit 0; fi\nexit 0\n")
            podman_stub.chmod(podman_stub.stat().st_mode | stat.S_IXUSR)

            base_env = {"PATH": f"{bin_dir}:/bin:/usr/bin"}
            # auto falls back to live podman when docker info fails
            res = subprocess.run(
                ["bash", "-c", f'source "{CONTAINER_RUNTIME_SH}" && detect_container_runtime'],
                env={**base_env, "SELFWARE_CONTAINER_RUNTIME": "auto"},
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stdout.strip(), "podman")

            # pinned dead docker must fail closed (no fallback to podman)
            pinned_dead = subprocess.run(
                ["bash", "-c", f'source "{CONTAINER_RUNTIME_SH}" && detect_container_runtime'],
                env={**base_env, "SELFWARE_CONTAINER_RUNTIME": "docker"},
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(pinned_dead.returncode, 0)

            # unknown runtime fails closed
            bad_rt = subprocess.run(
                ["bash", "-c", f'source "{CONTAINER_RUNTIME_SH}" && detect_container_runtime'],
                env={**base_env, "SELFWARE_CONTAINER_RUNTIME": "nerdctl"},
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(bad_rt.returncode, 0)

            # internal whitespace must fail closed with exit 2 (no internal space stripping)
            spaced_rt = subprocess.run(
                ["bash", "-c", f'source "{CONTAINER_RUNTIME_SH}" && detect_container_runtime'],
                env={**base_env, "SELFWARE_CONTAINER_RUNTIME": "doc ker"},
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(spaced_rt.returncode, 2)

            # leading/trailing whitespace and mixed case still normalize cleanly
            padded_rt = subprocess.run(
                ["bash", "-c", f'source "{CONTAINER_RUNTIME_SH}" && detect_container_runtime'],
                env={**base_env, "SELFWARE_CONTAINER_RUNTIME": "  PoDmAn  "},
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(padded_rt.returncode, 0, padded_rt.stderr)
            self.assertEqual(padded_rt.stdout.strip(), "podman")

            # Python runtime_cli matches identical behavior
            self.assertEqual(
                runtime_cli.detect_container_runtime({**base_env, "SELFWARE_CONTAINER_RUNTIME": "auto"}),
                "podman",
            )
            with self.assertRaises(RuntimeError):
                runtime_cli.detect_container_runtime({**base_env, "SELFWARE_CONTAINER_RUNTIME": "docker"})
            with self.assertRaises(RuntimeError):
                runtime_cli.detect_container_runtime({**base_env, "SELFWARE_CONTAINER_RUNTIME": "nerdctl"})
            with self.assertRaises(RuntimeError):
                runtime_cli.detect_container_runtime({**base_env, "SELFWARE_CONTAINER_RUNTIME": "doc ker"})

    def test_container_supports_memory_swap_rejects_no_value_and_zero(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bin_dir = Path(tmp) / "bin"
            bin_dir.mkdir()
            podman_stub = bin_dir / "podman"
            podman_stub.write_text(
                "#!/bin/sh\n"
                "case \"$*\" in\n"
                "  *Rootless*) echo false ;;\n"
                "  *SwapFree*) printf '%s\\n' \"$STUB_SWAP_FREE\" ;;\n"
                "  *SwapTotal*) printf '%s\\n' \"$STUB_SWAP_TOTAL\" ;;\n"
                "  *) exit 0 ;;\n"
                "esac\n"
            )
            podman_stub.chmod(podman_stub.stat().st_mode | stat.S_IXUSR)

            for swap_free, swap_total, expected_rc in (
                ("<no value>", "<no value>", 1),
                ("<no value>", "", 1),
                ("0", "0", 1),
                ("", "0", 1),
                ("-1", "0", 1),
                ("<no value>", "1048576", 0),
                ("1048576", "1048576", 0),
            ):
                with self.subTest(swap_free=swap_free, swap_total=swap_total):
                    res = subprocess.run(
                        ["bash", "-c", f'source "{CONTAINER_RUNTIME_SH}" && container_supports_memory_swap podman'],
                        env={
                            "PATH": f"{bin_dir}:/bin:/usr/bin",
                            "STUB_SWAP_FREE": swap_free,
                            "STUB_SWAP_TOTAL": swap_total,
                        },
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(res.returncode, expected_rc, res.stderr)

    def test_probe_timeout_fallback_without_coreutils_timeout_bounds_hanging_docker(self) -> None:
        import time

        with tempfile.TemporaryDirectory() as tmp:
            bin_dir = Path(tmp) / "bin"
            bin_dir.mkdir()
            docker_stub = bin_dir / "docker"
            docker_stub.write_text(
                "#!/bin/sh\n"
                "if [ \"$1\" = \"--version\" ]; then echo 'Docker version 29.0'; exit 0; fi\n"
                "if [ \"$1\" = \"info\" ]; then sleep 15; exit 0; fi\n"
                "exit 1\n"
            )
            docker_stub.chmod(docker_stub.stat().st_mode | stat.S_IXUSR)
            podman_stub = bin_dir / "podman"
            podman_stub.write_text("#!/bin/sh\nif [ \"$1\" = \"info\" ]; then exit 0; fi\nexit 0\n")
            podman_stub.chmod(podman_stub.stat().st_mode | stat.S_IXUSR)

            started = time.monotonic()
            res = subprocess.run(
                ["bash", "-c", f'source "{CONTAINER_RUNTIME_SH}" && detect_container_runtime'],
                env={"PATH": f"{bin_dir}:/bin:/usr/bin", "SELFWARE_CONTAINER_RUNTIME": "auto"},
                capture_output=True,
                text=True,
                timeout=12,
                check=False,
            )
            elapsed = time.monotonic() - started
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stdout.strip(), "podman")
            self.assertLess(elapsed, 11.0)

    def test_os_matrix_runner_help_without_daemon_and_fails_closed_on_invalid_runtime(self) -> None:
        help_res = subprocess.run(
            ["bash", str(RUNNER_SCRIPT), "--help"],
            env={"PATH": "/bin:/usr/bin"},
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(help_res.returncode, 0, help_res.stderr)

        bad_res = subprocess.run(
            ["bash", str(RUNNER_SCRIPT)],
            env={"PATH": "/bin:/usr/bin", "SELFWARE_CONTAINER_RUNTIME": "nerdctl"},
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(bad_res.returncode, 0)
        self.assertIn("nerdctl", bad_res.stderr)

    def test_dockerfiles_use_fully_qualified_base_images(self) -> None:
        for rel in (
            "Dockerfile",
            "tests/Dockerfile.validation",
            "tests/Dockerfile.os-matrix",
            "deploy/contained/Dockerfile",
        ):
            text = (REPO_ROOT / rel).read_text(encoding="utf-8")
            for line in text.splitlines():
                stripped = line.strip()
                if stripped.startswith("FROM "):
                    image = stripped.split()[1]
                    self.assertIn("/", image, f"unqualified FROM image '{image}' in {rel}")


if __name__ == "__main__":
    unittest.main()
