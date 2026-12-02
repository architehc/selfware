"""Regression tests for Grok review 02173808 & c6e119dd Slice 10 scripts, workflows, CI, and JetBrains."""

from pathlib import Path
import os
import re
import stat
import subprocess
import tempfile
import unittest


REPO_ROOT = Path(__file__).resolve().parents[2]


def _write_exec(path: Path, body: str) -> None:
    path.write_text(body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def _run_unlock_with_stubs(
    sudo_script: str,
    docker_script: str,
    iptables_save_script=None,
    sudo_pw=None,
) -> subprocess.CompletedProcess:
    with tempfile.TemporaryDirectory() as tmp:
        bin_dir = Path(tmp) / "bin"
        bin_dir.mkdir()
        _write_exec(bin_dir / "sudo", sudo_script)
        _write_exec(bin_dir / "docker", docker_script)
        if iptables_save_script is not None:
            _write_exec(bin_dir / "iptables-save", iptables_save_script)
        env = os.environ.copy()
        env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
        env["STATE_DIR"] = tmp
        if sudo_pw is None:
            env.pop("SUDO_PW", None)
        else:
            env["SUDO_PW"] = sudo_pw
        return subprocess.run(
            ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "unlock"],
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )


class Slice10ScriptsAndEditorsTests(unittest.TestCase):
    def test_contained_deploy_has_no_hardcoded_ngrok_or_password_leak_or_false_unlock(self):
        toml_text = (REPO_ROOT / "deploy/contained/selfware-contained.toml").read_text()
        script_text = (REPO_ROOT / "deploy/contained/run-contained.sh").read_text()

        assert "ngrok.app" not in toml_text
        assert "e97b8112d15a" not in toml_text
        assert "ngrok.app" not in script_text
        assert "e97b8112d15a" not in script_text

        # Password must never be exported or passed via `echo "$SUDO_PW" | sudo -S`.
        assert "export SUDO_PASS" not in script_text
        assert 'echo "$SUDO_PW"' not in script_text
        assert "unset SUDO_PW" in script_text

        # Unlock must not duplicate DOCKER-USER (`iptables -D DOCKER-USER ${line#-A }`) or mask errors with `|| true`.
        assert "iptables -D DOCKER-USER ${line#-A }" not in script_text
        assert 'iptables -D "${rule_args[@]}"' in script_text
        assert "failed to remove all DOCKER-USER rules" in script_text

        # `iptables-save` must NEVER be masked by `|| true` or piped directly with `|| true`.
        save_lines = [line for line in script_text.splitlines() if "iptables-save" in line]
        assert len(save_lines) == 2, f"expected pre-delete and post-delete iptables-save calls, got {save_lines!r}"
        for line in save_lines:
            assert "|| true" not in line, f"iptables-save line masks errors with `|| true`: {line!r}"
            assert "|" not in line, f"iptables-save must be captured before piping to grep: {line!r}"
        assert not re.search(r"iptables-save[^\n]*\|\|\s*true", script_text)

        # `egress lockdown removed` must only appear after the second iptables-save verification.
        second_save_idx = script_text.rfind("iptables-save")
        removed_idx = script_text.find("egress lockdown removed")
        assert second_save_idx != -1 and removed_idx > second_save_idx

        # Run must not default to `-m yolo` unconditionally.
        assert "run -m yolo" not in script_text
        assert "SELFWARE_MODE" in script_text
        assert "SELFWARE_FORWARD_API_KEY" in script_text

        subprocess.run(["bash", "-n", str(REPO_ROOT / "deploy/contained/run-contained.sh")], check=True)

    def test_contained_unlock_fails_honestly_when_iptables_save_or_cleanup_fails(self):
        docker_stub = (
            "#!/bin/bash\n"
            "echo \"$*\" >> \"$STATE_DIR/docker.log\"\n"
            "exit 0\n"
        )
        passthrough_sudo = (
            "#!/bin/bash\n"
            "if [ \"${1:-}\" = \"-S\" ]; then shift; fi\n"
            "if [ \"${1:-}\" = \"-p\" ]; then shift 2; fi\n"
            "exec \"$@\"\n"
        )

        # 1a. Stub `iptables-save` itself returning exit 1 in temp PATH (both passwordless and SUDO_PW):
        for pw in (None, "test-pw"):
            res = _run_unlock_with_stubs(
                passthrough_sudo,
                docker_stub,
                iptables_save_script="#!/bin/bash\nexit 1\n",
                sudo_pw=pw,
            )
            assert res.returncode != 0, (
                f"failed iptables-save binary must abort unlock (pw={pw!r}): {res.stdout!r} {res.stderr!r}"
            )
            assert "egress lockdown removed" not in res.stdout

        # 1b. `sudo` itself failing on first iptables-save: must exit non-zero and must NOT report removal.
        res = _run_unlock_with_stubs(
            "#!/bin/bash\nif [ \"$1\" = \"iptables-save\" ]; then exit 1; fi\nexit 0\n",
            docker_stub,
        )
        assert res.returncode != 0, f"failed first iptables-save must abort unlock: {res.stdout!r} {res.stderr!r}"
        assert "egress lockdown removed" not in res.stdout

        # 2. Second iptables-save fails after deletes: must exit non-zero and must NOT report removal.
        res = _run_unlock_with_stubs(
            "#!/bin/bash\n"
            "if [ \"$1\" = \"iptables-save\" ]; then\n"
            "  if [ -f \"$STATE_DIR/seen_save\" ]; then exit 1; fi\n"
            "  touch \"$STATE_DIR/seen_save\"\n"
            "  echo '-A DOCKER-USER -s 172.29.0.0/24 -j DROP'\n"
            "  exit 0\n"
            "fi\n"
            "exit 0\n",
            docker_stub,
        )
        assert res.returncode != 0, f"failed post-delete iptables-save must abort unlock: {res.stdout!r} {res.stderr!r}"
        assert "egress lockdown removed" not in res.stdout

        # 3. Leftover rule after delete: must fail non-zero and must NOT report removal.
        res = _run_unlock_with_stubs(
            "#!/bin/bash\n"
            "if [ \"$1\" = \"iptables-save\" ]; then\n"
            "  echo '-A DOCKER-USER -s 172.29.0.0/24 -j DROP'\n"
            "  exit 0\n"
            "fi\n"
            "exit 0\n",
            docker_stub,
        )
        assert res.returncode != 0
        assert "failed to remove all DOCKER-USER rules" in res.stderr
        assert "egress lockdown removed" not in res.stdout

        # 4. Both saves succeed and deletes clear all rules: exits 0 and prints removal.
        res = _run_unlock_with_stubs(
            "#!/bin/bash\n"
            "if [ \"$1\" = \"iptables-save\" ]; then\n"
            "  if [ -f \"$STATE_DIR/deleted\" ]; then\n"
            "    echo '-A DOCKER-USER -j RETURN'\n"
            "  else\n"
            "    echo '-A DOCKER-USER -s 172.29.0.0/24 -d 1.2.3.4/32 -j ACCEPT'\n"
            "    echo '-A DOCKER-USER -s 172.29.0.0/24 -j DROP'\n"
            "  fi\n"
            "  exit 0\n"
            "fi\n"
            "if [ \"$1\" = \"iptables\" ] && [ \"$2\" = \"-D\" ] && [ \"$3\" = \"DOCKER-USER\" ]; then\n"
            "  if [ \"$4\" = \"DOCKER-USER\" ]; then exit 99; fi\n"
            "  touch \"$STATE_DIR/deleted\"\n"
            "  exit 0\n"
            "fi\n"
            "exit 1\n",
            docker_stub,
        )
        assert res.returncode == 0, f"clean unlock should succeed: {res.stdout!r} {res.stderr!r}"
        assert "egress lockdown removed" in res.stdout

        # 5. Clean no-op unlock (zero matching rules initially) succeeds under set -euo pipefail.
        res = _run_unlock_with_stubs(
            "#!/bin/bash\n"
            "if [ \"$1\" = \"iptables-save\" ]; then\n"
            "  echo '-A DOCKER-USER -j RETURN'\n"
            "  exit 0\n"
            "fi\n"
            "exit 1\n",
            docker_stub,
        )
        assert res.returncode == 0, f"no-op unlock should succeed: {res.stdout!r} {res.stderr!r}"
        assert "egress lockdown removed" in res.stdout

    def test_jetbrains_codemap_escapes_json_and_sets_nonce_csp(self):
        kt_text = (REPO_ROOT / "editors/jetbrains/src/CodeMapToolWindowFactory.kt").read_text()

        assert "const graph = $graphJson" not in kt_text
        assert 'type="application/json"' in kt_text
        assert "JSON.parse" in kt_text
        assert "Content-Security-Policy" in kt_text
        assert "script-src 'nonce-$nonce'" in kt_text
        for escaped in ("\\\\u003c", "\\\\u003e", "\\\\u0026", "\\\\u2028", "\\\\u2029"):
            assert escaped in kt_text, f"missing escape {escaped} in CodeMapToolWindowFactory.kt"

    def test_security_and_ci_workflows_pin_trivy_and_share_documented_audit_ignores(self):
        sec_text = (REPO_ROOT / ".github/workflows/security.yml").read_text()
        ci_text = (REPO_ROOT / ".github/workflows/ci.yml").read_text()

        assert "aquasecurity/trivy-action@master" not in sec_text
        assert "aquasecurity/trivy-action@ed142fd0673e97e23eac54620cfb913e5ce36c25" in sec_text
        assert "exit-code: '1'" in sec_text
        assert "if: always()" in sec_text

        sec_ignores = sorted(set(re.findall(r"--ignore\s+(RUSTSEC-\d{4}-\d{4})", sec_text)))
        ci_ignores = sorted(set(re.findall(r"--ignore\s+(RUSTSEC-\d{4}-\d{4})", ci_text)))
        assert sec_ignores, "expected RUSTSEC ignores in security.yml"
        assert sec_ignores == ci_ignores, f"divergent cargo-audit ignore lists: {sec_ignores} vs {ci_ignores}"

        for advisory in sec_ignores:
            assert f"# - {advisory}:" in sec_text, f"{advisory} missing inline reason in security.yml"
            assert f"# - {advisory}:" in ci_text, f"{advisory} missing inline reason in ci.yml"

    def test_ci_parity_and_live_endpoint_scripts_enforce_honest_gates(self):
        parity_text = (REPO_ROOT / "scripts/check_ci_parity.sh").read_text()
        live_text = (REPO_ROOT / "scripts/live_endpoint_check.sh").read_text()

        assert "CHECK_FORMAL_REQUIRE_LEAN=1" in parity_text

        assert "trust \"$WORK/live.toml\" -q > /dev/null 2>&1 || true" not in live_text
        assert "--mode yolo" not in live_text
        assert "--mode normal" in live_text
        assert "git status --porcelain" in live_text

        subprocess.run(["bash", "-n", str(REPO_ROOT / "scripts/check_ci_parity.sh")], check=True)
        subprocess.run(["bash", "-n", str(REPO_ROOT / "scripts/live_endpoint_check.sh")], check=True)

    def test_product_workflows_mark_verification_and_smoke_tests_required_with_non_empty_guard(self):
        delivery_text = (REPO_ROOT / "workflows/product_delivery.yml").read_text()
        release_text = (REPO_ROOT / "workflows/product_release.yml").read_text()

        assert 'if: "non_empty(verification_command)"' in delivery_text
        assert 'if: "non_empty(smoke_test_command)"' in release_text
        assert "required: false" not in delivery_text.split("id: verify_repo", 1)[1]
        assert "required: false" not in release_text.split("id: smoke_tests", 1)[1]


if __name__ == "__main__":
    unittest.main()
