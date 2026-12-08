import importlib.util
import json
import sys
import tempfile
import unittest
import urllib.request
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parents[2]
E2E_SCRIPT = REPO_ROOT / "tests" / "docker_cli_e2e.py"
DOCKERFILE_MATRIX = REPO_ROOT / "tests" / "Dockerfile.os-matrix"
RUNNER_SCRIPT = REPO_ROOT / "tests" / "run_docker_os_matrix.sh"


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
        # Ensure runner cleans ephemeral images and caps BuildKit cache by default
        self.assertIn('docker image rm -f "$image_tag"', runner_text)
        self.assertIn('docker builder prune -f --reserved-space "$DOCKER_CACHE_CAP"', runner_text)


if __name__ == "__main__":
    unittest.main()
