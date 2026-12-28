"""Regression tests for Grok review 02173808 & c6e119dd Slice 10 scripts, workflows, CI, and JetBrains."""

from pathlib import Path
import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
import zipfile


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

        # Unlock must not duplicate DOCKER-USER (`iptables -D DOCKER-USER ${line#-A }`), split rules via `read -r -a rule_args`, or mask errors with `|| true`.
        assert "iptables -D DOCKER-USER ${line#-A }" not in script_text
        assert "read -r -a rule_args" not in script_text
        assert 'run_iptables -D DOCKER-USER "${rule_tokens[@]:2}"' in script_text
        assert 'run_ip6tables -D DOCKER-USER "${rule_tokens[@]:2}"' in script_text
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
            "  echo '-A DOCKER-USER -s 172.29.0.0/24 -m comment --comment \"selfware-contained:contained-egress\" -j DROP'\n"
            "  exit 0\n"
            "fi\n"
            "exit 0\n",
            docker_stub,
        )
        assert res.returncode != 0, f"failed post-delete iptables-save must abort unlock: {res.stdout!r} {res.stderr!r}"
        assert "egress lockdown removed" not in res.stdout

        # 3. Leftover tagged rule after delete: must fail non-zero and must NOT report removal.
        res = _run_unlock_with_stubs(
            "#!/bin/bash\n"
            "if [ \"$1\" = \"iptables-save\" ]; then\n"
            "  echo '-A DOCKER-USER -s 172.29.0.0/24 -m comment --comment \"selfware-contained:contained-egress\" -j DROP'\n"
            "  exit 0\n"
            "fi\n"
            "exit 0\n",
            docker_stub,
        )
        assert res.returncode != 0
        assert "failed to remove all DOCKER-USER rules" in res.stderr
        assert "egress lockdown removed" not in res.stdout

        # 4. Both saves succeed, tagged rules are deleted cleanly, AND untagged operator DOCKER-USER rules
        #    on the same subnet are preserved untouched!
        res = _run_unlock_with_stubs(
            "#!/bin/bash\n"
            "if [ \"$1\" = \"iptables-save\" ]; then\n"
            "  if [ -f \"$STATE_DIR/deleted\" ]; then\n"
            "    echo '-A DOCKER-USER -s 172.29.0.0/24 -d 10.99.0.1/32 -j ACCEPT'\n"
            "    echo '-A DOCKER-USER -j RETURN'\n"
            "  else\n"
            "    echo '-A DOCKER-USER -s 172.29.0.0/24 -d 10.99.0.1/32 -j ACCEPT'\n"
            "    echo '-A DOCKER-USER -s 172.29.0.0/24 -d 1.2.3.4/32 -p tcp -m tcp --dport 443 -m comment --comment \"selfware-contained:contained-egress\" -j ACCEPT'\n"
            "    echo '-A DOCKER-USER -s 172.29.0.0/24 -m comment --comment \"selfware-contained:contained-egress\" -j DROP'\n"
            "  fi\n"
            "  exit 0\n"
            "fi\n"
            "if [ \"$1\" = \"iptables\" ] && [ \"$2\" = \"-D\" ] && [ \"$3\" = \"DOCKER-USER\" ]; then\n"
            "  if [ \"$4\" = \"DOCKER-USER\" ]; then exit 99; fi\n"
            "  for a in \"$@\"; do\n"
            "    if [ \"$a\" = \"10.99.0.1/32\" ]; then echo 'DELETED_OPERATOR_RULE' >&2; exit 98; fi\n"
            "    if [ \"$a\" = '\"selfware-contained:contained-egress\"' ]; then echo 'UNSTRIPPED_COMMENT_QUOTES' >&2; exit 97; fi\n"
            "  done\n"
            "  touch \"$STATE_DIR/deleted\"\n"
            "  exit 0\n"
            "fi\n"
            "exit 1\n",
            docker_stub,
        )
        assert res.returncode == 0, f"clean unlock should succeed while preserving untagged rules: {res.stdout!r} {res.stderr!r}"
        assert "egress lockdown removed" in res.stdout

        # 5. Clean no-op unlock (only untagged operator rule + RETURN initially) succeeds without calling iptables -D.
        res = _run_unlock_with_stubs(
            "#!/bin/bash\n"
            "if [ \"$1\" = \"iptables-save\" ]; then\n"
            "  echo '-A DOCKER-USER -s 172.29.0.0/24 -d 10.99.0.1/32 -j ACCEPT'\n"
            "  echo '-A DOCKER-USER -j RETURN'\n"
            "  exit 0\n"
            "fi\n"
            "exit 1\n",
            docker_stub,
        )
        assert res.returncode == 0, f"no-op unlock should succeed and leave operator rules untouched: {res.stdout!r} {res.stderr!r}"
        assert "egress lockdown removed" in res.stdout

        # 6. Lockdown parses target port from SELFWARE_ENDPOINT, tags rules with selfware-contained:contained-egress,
        #    and run mounts bounded /work tmpfs while refusing symlinked SELFWARE_CONTAINED_WORKDIR.
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            bin_dir = tmp_path / "bin"
            bin_dir.mkdir()
            ipt_log = tmp_path / "iptables.log"
            docker_log = tmp_path / "docker.log"
            _write_exec(
                bin_dir / "sudo",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"-S\" ]; then shift; fi\n"
                "if [ \"${1:-}\" = \"-p\" ]; then shift 2; fi\n"
                "chain_file=\"$STATE_DIR/docker_user.chain\"\n"
                "if [ ! -f \"$chain_file\" ]; then\n"
                "  printf '%s\\n' '-N DOCKER-USER' '-A DOCKER-USER -j RETURN' > \"$chain_file\"\n"
                "fi\n"
                "if [ \"$1\" = \"iptables\" ] && [ \"$2\" = \"-C\" ]; then exit 1; fi\n"
                "if [ \"$1\" = \"iptables\" ] && [ \"$2\" = \"-S\" ]; then\n"
                "  if [ \"${FAIL_IPTABLES_VERIFY:-0}\" = \"1\" ]; then exit 1; fi\n"
                "  cat \"$chain_file\"\n"
                "  exit 0\n"
                "fi\n"
                "echo \"$*\" >> \"$STATE_DIR/iptables.log\"\n"
                "if [ \"$1\" = \"iptables\" ] && [ \"$2\" = \"-I\" ]; then\n"
                "  shift 2\n"
                "  tmp_chain=\"$chain_file.tmp\"\n"
                "  head -n 1 \"$chain_file\" > \"$tmp_chain\"\n"
                "  printf -- '-A %s\\n' \"$*\" >> \"$tmp_chain\"\n"
                "  tail -n +2 \"$chain_file\" >> \"$tmp_chain\"\n"
                "  mv \"$tmp_chain\" \"$chain_file\"\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\n"
                "echo \"$*\" >> \"$STATE_DIR/docker.log\"\n"
                "if [ \"${1:-}\" = \"network\" ] && [ \"${2:-}\" = \"inspect\" ]; then\n"
                "  if [ \"${3:-}\" = \"--format\" ]; then\n"
                "    case \"${4:-}\" in\n"
                "      *EnableIPv6*) echo 'false' ;;\n"
                "      *Subnet*) echo '172.29.0.0/24' ;;\n"
                "    esac\n"
                "  else\n"
                "    echo '[{\"EnableIPv6\":false,\"IPAM\":{\"Config\":[{\"Subnet\":\"172.29.0.0/24\"}]}}]'\n"
                "  fi\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(bin_dir / "dig", "#!/bin/bash\necho '203.0.113.10'\n")

            base_env = os.environ.copy()
            base_env["PATH"] = f"{bin_dir}:{base_env.get('PATH', '')}"
            base_env["STATE_DIR"] = str(tmp_path)
            base_env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
            base_env.pop("ALLOWED_HOST", None)
            base_env.pop("ALLOWED_PORT", None)

            # Invalid port 70000 fails closed
            bad_env = dict(base_env, SELFWARE_ENDPOINT="https://llm.example.com:70000/v1")
            res_bad_port = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "lockdown"],
                env=bad_env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_bad_port.returncode != 0

            # Pre-run lockdown guard: calling `run` BEFORE `lockdown` MUST fail closed without launching docker
            uncontained_env = dict(base_env, SELFWARE_ENDPOINT="https://llm.example.com:8443/v1")
            res_uncontained = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo must-not-run"],
                env=uncontained_env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_uncontained.returncode != 0
            assert "DOCKER-USER" in res_uncontained.stderr
            assert not docker_log.exists() or "run --rm" not in docker_log.read_text()

            # http:// defaults to TCP 80; https:// with :8443 scopes ACCEPT strictly to --dport 8443 + comment tag
            lock_env = dict(base_env, SELFWARE_ENDPOINT="https://llm.example.com:8443/v1")
            res_lock = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "lockdown"],
                env=lock_env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_lock.returncode == 0, res_lock.stderr
            ipt_calls = ipt_log.read_text()
            assert "-p tcp --dport 8443 -m comment --comment selfware-contained:contained-egress -j ACCEPT" in ipt_calls
            assert "-s 172.29.0.0/24 -m comment --comment selfware-contained:contained-egress -j DROP" in ipt_calls

            # If pre-run firewall verification fails (`iptables -S` error), `run` MUST NOT launch container
            fail_verify_env = dict(lock_env, FAIL_IPTABLES_VERIFY="1")
            if docker_log.exists():
                docker_log.unlink()
            res_fail_verify = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo must-not-run"],
                env=fail_verify_env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_fail_verify.returncode != 0
            assert not docker_log.exists() or "run --rm" not in docker_log.read_text()

            # Default run mounts bounded /work tmpfs
            res_run = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo hi"],
                env=lock_env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_run.returncode == 0, res_run.stderr
            assert "/work:rw,noexec,nosuid,nodev,size=512m,mode=1777" in docker_log.read_text()

            # Symlinked SELFWARE_CONTAINED_WORKDIR is refused
            real_sub = tmp_path / "real_work"
            real_sub.mkdir()
            sym_sub = tmp_path / "sym_work"
            sym_sub.symlink_to(real_sub)
            sym_env = dict(lock_env, SELFWARE_CONTAINED_WORKDIR=str(sym_sub))
            res_sym = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo hi"],
                env=sym_env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_sym.returncode != 0
            assert "symlink" in res_sym.stderr.lower()

    def test_contained_verify_lockdown_enforces_exact_subnet_dest_and_rejects_untagged_accept(self):
        with tempfile.TemporaryDirectory(prefix="slice10_lockdown_exact_") as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            docker_log = root / "docker.log"
            chain_v4 = root / "v4.chain"
            chain_v6 = root / "v6.chain"

            _write_exec(
                bin_dir / "sudo",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"-S\" ]; then shift; fi\n"
                "if [ \"${1:-}\" = \"-p\" ]; then shift 2; fi\n"
                "if [ \"${1:-}\" = \"iptables\" ] && [ \"${2:-}\" = \"-S\" ]; then\n"
                "  cat \"$STATE_DIR/v4.chain\"\n"
                "  exit 0\n"
                "fi\n"
                "if [ \"${1:-}\" = \"ip6tables\" ] && [ \"${2:-}\" = \"-S\" ]; then\n"
                "  cat \"$STATE_DIR/v6.chain\"\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\n"
                "echo \"$*\" >> \"$STATE_DIR/docker.log\"\n"
                "if [ \"${1:-}\" = \"network\" ] && [ \"${2:-}\" = \"inspect\" ]; then\n"
                "  if [ \"${3:-}\" = \"--format\" ]; then\n"
                "    case \"${4:-}\" in\n"
                "      *EnableIPv6*) printf '%s\\n' \"${MOCK_IPV6_ENABLED:-false}\" ;;\n"
                "      *Subnet*)\n"
                "        [ -n \"${MOCK_NET_SUBNET:-}\" ] && printf '%s\\n' \"$MOCK_NET_SUBNET\"\n"
                "        [ -n \"${MOCK_IPV6_SUBNET:-}\" ] && printf '%s\\n' \"$MOCK_IPV6_SUBNET\"\n"
                "        exit 0\n"
                "        ;;\n"
                "    esac\n"
                "    exit 0\n"
                "  fi\n"
                "  if [ -n \"${MOCK_NET_JSON:-}\" ]; then\n"
                "    printf '%s\\n' \"$MOCK_NET_JSON\"\n"
                "  fi\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(bin_dir / "dig", "#!/bin/bash\necho '203.0.113.10'\n")

            tag = "selfware-contained:contained-egress"
            good_accept = (
                f'-A DOCKER-USER -s 172.29.0.0/24 -d 203.0.113.10/32 -p tcp -m tcp --dport 8443 '
                f'-m comment --comment "{tag}" -j ACCEPT'
            )
            good_drop = f'-A DOCKER-USER -s 172.29.0.0/24 -m comment --comment "{tag}" -j DROP'

            def _run_contained(
                v4_rules: list[str],
                *,
                net_subnet: str = "172.29.0.0/24",
                ipv6_enabled: str = "false",
                ipv6_subnet: str = "",
                v6_rules=None,
                net_json: str = "",
            ) -> subprocess.CompletedProcess:
                if docker_log.exists():
                    docker_log.unlink()
                chain_v4.write_text("\n".join(["-N DOCKER-USER", *v4_rules]) + "\n")
                chain_v6.write_text("\n".join(["-N DOCKER-USER", *(v6_rules or ["-A DOCKER-USER -j RETURN"])]) + "\n")
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["STATE_DIR"] = str(root)
                env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
                env["SELFWARE_ENDPOINT"] = "https://llm.example.com:8443/v1"
                env["MOCK_NET_SUBNET"] = net_subnet
                env["MOCK_IPV6_ENABLED"] = ipv6_enabled
                env["MOCK_IPV6_SUBNET"] = ipv6_subnet
                if net_json:
                    env["MOCK_NET_JSON"] = net_json
                else:
                    env.pop("MOCK_NET_JSON", None)
                env.pop("ALLOWED_HOST", None)
                env.pop("ALLOWED_PORT", None)
                return subprocess.run(
                    ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo probe"],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )

            def _assert_blocked(res: subprocess.CompletedProcess, label: str) -> None:
                self.assertNotEqual(res.returncode, 0, f"expected fail-closed for {label}: {res.stdout}\n{res.stderr}")
                logged = docker_log.read_text() if docker_log.exists() else ""
                self.assertNotIn("run --rm", logged, f"container must NEVER launch when {label} fails verification")

            # 1. Empty / missing IPv4 subnet from `docker network inspect` -> fails closed
            _assert_blocked(
                _run_contained([good_accept, good_drop, "-A DOCKER-USER -j RETURN"], net_subnet=""),
                "empty network inspect subnet",
            )

            # 2. Exact subnet mismatch between `docker network inspect` and DOCKER-USER rules -> fails closed
            for mismatched_inspect_subnet in ("172.30.0.0/24", "172.29.0.0/16", "172.29.0.0/25"):
                _assert_blocked(
                    _run_contained(
                        [good_accept, good_drop, "-A DOCKER-USER -j RETURN"],
                        net_subnet=mismatched_inspect_subnet,
                    ),
                    f"network inspect subnet mismatch ({mismatched_inspect_subnet})",
                )
            # Also fail if ACCEPT matches live subnet while DROP has wrong subnet
            _assert_blocked(
                _run_contained(
                    [
                        good_accept,
                        f'-A DOCKER-USER -s 172.30.0.0/24 -m comment --comment "{tag}" -j DROP',
                        "-A DOCKER-USER -j RETURN",
                    ]
                ),
                "tagged DROP rule with mismatched subnet",
            )

            # 3. Wrong, wider, or missing `-d $TARGET_IP/32` on tagged ACCEPT (or extra wider tagged ACCEPT) -> fails closed
            bad_tagged_accept_cases = [
                (
                    "missing -d",
                    [
                        f'-A DOCKER-USER -s 172.29.0.0/24 -p tcp -m tcp --dport 8443 -m comment --comment "{tag}" -j ACCEPT',
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                ),
                (
                    "wrong -d IP",
                    [
                        f'-A DOCKER-USER -s 172.29.0.0/24 -d 198.51.100.99/32 -p tcp -m tcp --dport 8443 -m comment --comment "{tag}" -j ACCEPT',
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                ),
                (
                    "wider /24 -d CIDR",
                    [
                        f'-A DOCKER-USER -s 172.29.0.0/24 -d 203.0.113.0/24 -p tcp -m tcp --dport 8443 -m comment --comment "{tag}" -j ACCEPT',
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                ),
                (
                    "wrong protocol udp",
                    [
                        f'-A DOCKER-USER -s 172.29.0.0/24 -d 203.0.113.10/32 -p udp --dport 8443 -m comment --comment "{tag}" -j ACCEPT',
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                ),
                (
                    "leftover wider tagged ACCEPT alongside valid tagged ACCEPT",
                    [
                        good_accept,
                        f'-A DOCKER-USER -s 172.29.0.0/24 -d 198.51.100.5/32 -p tcp --dport 443 -m comment --comment "{tag}" -j ACCEPT',
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                ),
                (
                    "narrowed tagged DROP with -p tcp",
                    [
                        good_accept,
                        f'-A DOCKER-USER -s 172.29.0.0/24 -p tcp -m comment --comment "{tag}" -j DROP',
                        "-A DOCKER-USER -j RETURN",
                    ],
                ),
            ]
            for label, rules in bad_tagged_accept_cases:
                _assert_blocked(_run_contained(rules), label)

            # 4. Earlier untagged ACCEPT or RETURN (global, same-subnet, supernet, sub-host, negated, or comment-spoofed) before DROP -> fails closed
            early_untagged_bypasses = [
                ("global untagged ACCEPT", "-A DOCKER-USER -j ACCEPT"),
                ("0.0.0.0/0 untagged ACCEPT", "-A DOCKER-USER -s 0.0.0.0/0 -j ACCEPT"),
                ("same-subnet untagged ACCEPT", "-A DOCKER-USER -s 172.29.0.0/24 -j ACCEPT"),
                ("same-subnet dst-scoped untagged ACCEPT", "-A DOCKER-USER -s 172.29.0.0/24 -d 10.99.0.1/32 -j ACCEPT"),
                ("overlapping /16 supernet untagged ACCEPT", "-A DOCKER-USER -s 172.29.0.0/16 -j ACCEPT"),
                ("overlapping /32 container IP untagged ACCEPT", "-A DOCKER-USER -s 172.29.0.5/32 -j ACCEPT"),
                ("negated -s untagged ACCEPT", "-A DOCKER-USER ! -s 10.88.0.0/16 -j ACCEPT"),
                ("comment-spoofed -s untagged ACCEPT", '-A DOCKER-USER -m comment --comment "-s 10.88.0.0/16" -j ACCEPT'),
                ("same-subnet untagged RETURN", "-A DOCKER-USER -s 172.29.0.0/24 -j RETURN"),
                ("overlapping /16 untagged RETURN", "-A DOCKER-USER -s 172.29.0.0/16 -j RETURN"),
            ]
            for label, early_rule in early_untagged_bypasses:
                _assert_blocked(
                    _run_contained([early_rule, good_accept, good_drop, "-A DOCKER-USER -j RETURN"]),
                    label,
                )

            # 5. Valid exact ACCEPT + DROP lockdown (both standalone and with unrelated disjoint operator subnet rules) -> passes
            res_exact = _run_contained([good_accept, good_drop, "-A DOCKER-USER -j RETURN"])
            self.assertEqual(res_exact.returncode, 0, res_exact.stderr)
            self.assertIn("run --rm", docker_log.read_text())

            res_disjoint = _run_contained(
                [
                    "-A DOCKER-USER -s 10.88.0.0/16 -d 10.99.0.1/32 -j ACCEPT",
                    "-A DOCKER-USER -s 172.18.0.0/16 -j RETURN",
                    good_accept,
                    good_drop,
                    "-A DOCKER-USER -j ACCEPT",  # AFTER catch-all subnet DROP -> unreachable by contained subnet
                    "-A DOCKER-USER -j RETURN",
                ]
            )
            self.assertEqual(res_disjoint.returncode, 0, res_disjoint.stderr)
            self.assertIn("run --rm", docker_log.read_text())

            # 6. IPv6 enabled on network: enforces exact IPv6 subnet DROP and rejects earlier untagged IPv6 ACCEPT/RETURN
            good_v6_drop = f'-A DOCKER-USER -s fd00:dead:beef::/64 -m comment --comment "{tag}" -j DROP'
            _assert_blocked(
                _run_contained(
                    [good_accept, good_drop, "-A DOCKER-USER -j RETURN"],
                    ipv6_enabled="true",
                    ipv6_subnet="fd00:dead:beef::/64",
                    v6_rules=[
                        f'-A DOCKER-USER -s fd00:dead:cafe::/64 -m comment --comment "{tag}" -j DROP',
                        "-A DOCKER-USER -j RETURN",
                    ],
                ),
                "IPv6 DROP subnet mismatch",
            )
            _assert_blocked(
                _run_contained(
                    [good_accept, good_drop, "-A DOCKER-USER -j RETURN"],
                    ipv6_enabled="true",
                    ipv6_subnet="fd00:dead:beef::/64",
                    v6_rules=["-A DOCKER-USER -j ACCEPT", good_v6_drop, "-A DOCKER-USER -j RETURN"],
                ),
                "IPv6 early untagged ACCEPT",
            )
            res_v6_ok = _run_contained(
                [good_accept, good_drop, "-A DOCKER-USER -j RETURN"],
                ipv6_enabled="true",
                ipv6_subnet="fd00:dead:beef::/64",
                v6_rules=[
                    "-A DOCKER-USER -s 2001:db8::/32 -j ACCEPT",
                    good_v6_drop,
                    "-A DOCKER-USER -j RETURN",
                ],
            )
            self.assertEqual(res_v6_ok.returncode, 0, res_v6_ok.stderr)
            self.assertIn("run --rm", docker_log.read_text())

            # 7. Raw JSON `docker network inspect` fallback (when `--format` returns empty) also enforces exact subnet
            res_json_ok = _run_contained(
                [good_accept, good_drop, "-A DOCKER-USER -j RETURN"],
                net_subnet="",
                net_json='[{"EnableIPv6":false,"IPAM":{"Config":[{"Subnet":"172.29.0.0/24"}]}}]',
            )
            self.assertEqual(res_json_ok.returncode, 0, res_json_ok.stderr)
            _assert_blocked(
                _run_contained(
                    [good_accept, good_drop, "-A DOCKER-USER -j RETURN"],
                    net_subnet="",
                    net_json='[{"EnableIPv6":false,"IPAM":{"Config":[{"Subnet":"172.31.0.0/24"}]}}]',
                ),
                "JSON network inspect subnet mismatch",
            )

    def test_jetbrains_codemap_escapes_json_and_sets_nonce_csp(self):
        kt_text = (REPO_ROOT / "editors/jetbrains/src/CodeMapToolWindowFactory.kt").read_text()

        assert "const graph = $graphJson" not in kt_text
        assert 'type="application/json"' in kt_text
        assert "JSON.parse" in kt_text
        assert "Content-Security-Policy" in kt_text
        assert "script-src 'nonce-$nonce'" in kt_text
        for escaped in ("\\\\u003c", "\\\\u003e", "\\\\u0026", "\\\\u2028", "\\\\u2029"):
            assert escaped in kt_text, f"missing escape {escaped} in CodeMapToolWindowFactory.kt"

        # Path-prefix & symlink containment (`resolveContainedWorkspacePath` using `java.nio.file.Path.startsWith`
        # + `Files.isSymbolicLink` + `LinkOption.NOFOLLOW_LINKS`, never `canonicalPath` string prefix).
        assert "canonicalPath" not in kt_text
        assert "resolveContainedWorkspacePath" in kt_text
        assert "Files.isSymbolicLink" in kt_text
        assert "LinkOption.NOFOLLOW_LINKS" in kt_text
        assert "MAX_CODEGRAPH_BYTES" in kt_text
        assert "rawCandidate.startsWith(baseReal)" in kt_text
        assert "candidateReal.startsWith(baseReal)" in kt_text

    def test_vscode_extension_registers_codemap_webview_view_provider_and_bounds_graph_load(self):
        pkg_json = json.loads((REPO_ROOT / "vscode-selfware/package.json").read_text())
        ext_text = (REPO_ROOT / "vscode-selfware/src/extension.ts").read_text()

        contributed_views = pkg_json["contributes"]["views"]["selfware"]
        codemap_view = next(v for v in contributed_views if v["id"] == "selfware.codeMap")
        self.assertEqual(codemap_view["type"], "webview")

        self.assertIn("implements vscode.WebviewViewProvider", ext_text)
        self.assertIn("registerWebviewViewProvider", ext_text)
        self.assertIn("'selfware.codeMap'", ext_text)
        self.assertIn("resolveWebviewView", ext_text)
        self.assertIn("isSymbolicLink()", ext_text)
        self.assertIn("path.relative(", ext_text)
        self.assertIn("selfware graph . --json &gt; .selfware/codegraph.json", ext_text)
        self.assertNotIn("selfware graph . --format json", ext_text)

    def test_security_and_ci_workflows_pin_trivy_and_share_documented_audit_ignores(self):
        sec_text = (REPO_ROOT / ".github/workflows/security.yml").read_text()
        ci_text = (REPO_ROOT / ".github/workflows/ci.yml").read_text()
        deny_text = (REPO_ROOT / "deny.toml").read_text()

        assert "aquasecurity/trivy-action@master" not in sec_text
        assert "aquasecurity/trivy-action@ed142fd0673e97e23eac54620cfb913e5ce36c25" in sec_text
        assert "exit-code: '1'" in sec_text
        assert "if: always()" in sec_text

        sec_ignores = sorted(set(re.findall(r"--ignore\s+(RUSTSEC-\d{4}-\d{4})", sec_text)))
        ci_ignores = sorted(set(re.findall(r"--ignore\s+(RUSTSEC-\d{4}-\d{4})", ci_text)))

        try:
            import tomllib  # Python 3.11+

            deny_cfg = tomllib.loads(deny_text)
            deny_targets = list(deny_cfg["graph"]["targets"])
            deny_all_features = bool(deny_cfg["graph"].get("all-features", False))
            deny_ignores = sorted(set(deny_cfg["advisories"]["ignore"]))
        except ModuleNotFoundError:
            targets_m = re.search(r"targets\s*=\s*\[([^\]]+)\]", deny_text, re.S)
            assert targets_m, "missing targets = [...] in deny.toml"
            deny_targets = re.findall(r'"([^"]+)"', targets_m.group(1))
            deny_all_features = bool(re.search(r"^\s*all-features\s*=\s*true\b", deny_text, re.M))
            ignore_m = re.search(r"\[advisories\].*?ignore\s*=\s*\[([^\]]+)\]", deny_text, re.S)
            assert ignore_m, "missing [advisories] ignore = [...] in deny.toml"
            deny_ignores = sorted(set(re.findall(r'"(RUSTSEC-\d{4}-\d{4})"', ignore_m.group(1))))

        for required_target in (
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "aarch64-apple-darwin",
            "x86_64-pc-windows-msvc",
        ):
            self.assertIn(required_target, deny_targets, f"missing {required_target} in deny.toml targets")
        self.assertTrue(deny_all_features, "deny.toml [graph] must enable all-features = true")

        assert sec_ignores, "expected RUSTSEC ignores in security.yml"
        self.assertEqual(sec_ignores, ci_ignores, f"divergent cargo-audit ignore lists: {sec_ignores} vs {ci_ignores}")
        self.assertEqual(
            sec_ignores,
            deny_ignores,
            f"divergent deny.toml vs cargo-audit ignore lists: deny={deny_ignores} vs audit={sec_ignores}",
        )

        for advisory in sec_ignores:
            self.assertIn(f"# - {advisory}:", sec_text, f"{advisory} missing inline reason in security.yml")
            self.assertIn(f"# - {advisory}:", ci_text, f"{advisory} missing inline reason in ci.yml")
            self.assertIn(f"# - {advisory}:", deny_text, f"{advisory} missing inline reason in deny.toml")

    def test_ci_parity_and_live_endpoint_scripts_enforce_honest_gates(self):
        parity_text = (REPO_ROOT / "scripts/check_ci_parity.sh").read_text()
        live_text = (REPO_ROOT / "scripts/live_endpoint_check.sh").read_text()
        ci_text = (REPO_ROOT / ".github/workflows/ci.yml").read_text()
        k8s_text = (REPO_ROOT / "k8s/deployment.yaml").read_text()

        assert "CHECK_FORMAL_REQUIRE_LEAN=1" in parity_text
        assert "WORKING_TREE" in parity_text
        assert "--exclude-standard" in parity_text
        assert "tests/e2e_suite/run_e2e.py" in parity_text
        assert "tests/e2e_suite/run_r1_r4_e2e.py" in parity_text

        assert "tests/e2e_suite/run_e2e.py" in ci_text
        assert "tests/e2e_suite/run_r1_r4_e2e.py" in ci_text
        assert 'app.kubernetes.io/version: "0.9.35"' in k8s_text
        assert 'image: ghcr.io/architehc/selfware:v0.9.35' in k8s_text
        assert "imagePullPolicy: IfNotPresent" in k8s_text
        assert "allowPrivilegeEscalation: false" in k8s_text
        assert "readOnlyRootFilesystem: true" in k8s_text
        assert 'args: ["--help"]' not in k8s_text
        assert "mountPath: /home/selfware" in k8s_text
        assert "readinessProbe:" in k8s_text
        assert "livenessProbe:" in k8s_text
        assert 'command: ["selfware", "--version"]' in k8s_text

        assert "trust \"$WORK/live.toml\" -q > /dev/null 2>&1 || true" not in live_text
        assert "--mode yolo" not in live_text
        assert "--mode normal" in live_text
        assert "git status --porcelain" in live_text

        subprocess.run(["bash", "-n", str(REPO_ROOT / "scripts/check_ci_parity.sh")], check=True)
        subprocess.run(["bash", "-n", str(REPO_ROOT / "scripts/live_endpoint_check.sh")], check=True)

    def test_product_workflows_mark_verification_and_smoke_tests_required_with_non_empty_guard(self):
        build_text = (REPO_ROOT / "workflows/product_build.yml").read_text()
        delivery_text = (REPO_ROOT / "workflows/product_delivery.yml").read_text()
        release_text = (REPO_ROOT / "workflows/product_release.yml").read_text()

        assert "maybe_verify" not in delivery_text
        assert "maybe_smoke_test" not in release_text
        assert 'if: "non_empty(verification_command)"' not in delivery_text
        assert 'if: "non_empty(smoke_test_command)"' not in release_text
        assert 'command: "${verification_command}"' in delivery_text
        assert 'command: "${smoke_test_command}"' in release_text
        assert 'default: ""' not in build_text
        assert 'default: ""' not in delivery_text
        assert 'default: ""' not in release_text
        assert "git --version" not in build_text
        assert "git --version" not in delivery_text
        assert "git --version" not in release_text
        assert "required: false" not in delivery_text.split("id: verify_repo", 1)[1]
        assert "required: false" not in release_text.split("id: smoke_tests", 1)[1]

        # Verify `verification_command` and `smoke_test_command` inputs are `required: true` with NO `default:`
        for wf_name, wf_text, input_names in (
            ("product_build.yml", build_text, ("verification_command", "smoke_test_command")),
            ("product_delivery.yml", delivery_text, ("verification_command",)),
            ("product_release.yml", release_text, ("smoke_test_command",)),
        ):
            inputs_section = wf_text.split("outputs:", 1)[0]
            for input_name in input_names:
                tail = inputs_section.split(f"- name: {input_name}", 1)[1]
                block = tail.split("\n  - name: ", 1)[0]
                self.assertIn("required: true", block, f"{wf_name} {input_name} must be required: true")
                self.assertNotIn("default:", block, f"{wf_name} {input_name} must not have a vacuous default")

    def test_contained_podman_unlock_and_rootless_lockdown_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            bin_dir = Path(tmp) / "bin"
            bin_dir.mkdir()
            _write_exec(bin_dir / "docker", "#!/bin/bash\nexit 1\n")
            _write_exec(
                bin_dir / "podman",
                "#!/bin/bash\n"
                "if [ \"$1\" = \"info\" ] && [ \"${2:-}\" = \"--format\" ]; then echo true; exit 0; fi\n"
                "echo \"$*\" >> \"$STATE_DIR/podman.log\"\n"
                "exit 0\n",
            )
            _write_exec(bin_dir / "sudo", "#!/bin/bash\nexec \"$@\"\n")
            _write_exec(bin_dir / "iptables-save", "#!/bin/bash\necho '-A DOCKER-USER -j RETURN'\n")
            env = os.environ.copy()
            env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
            env["STATE_DIR"] = tmp
            env["SELFWARE_CONTAINER_RUNTIME"] = "auto"

            # unlock falls back from dead docker to live podman
            res_unlock = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "unlock"],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_unlock.returncode == 0, res_unlock.stderr
            assert "egress lockdown removed" in res_unlock.stdout
            assert (Path(tmp) / "podman.log").exists()

            # rootless podman lockdown fails closed honestly
            env["ALLOWED_HOST"] = "llm.example.com"
            res_lock = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "lockdown"],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            assert res_lock.returncode != 0
            assert "rootless Podman" in res_lock.stderr

    def test_bash_syntax_for_slice10_389e8c46_scripts(self):
        for rel in (
            "scripts/mobile_simulator_validation.sh",
            "tests/run_docker_os_matrix.sh",
            "scripts/swebench_eval.sh",
        ):
            subprocess.run(["bash", "-n", str(REPO_ROOT / rel)], check=True)

    def _setup_hermetic_mobile_repo(self, root: Path) -> tuple[Path, Path]:
        scripts_dir = root / "scripts"
        scripts_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(
            REPO_ROOT / "scripts/mobile_simulator_validation.sh",
            scripts_dir / "mobile_simulator_validation.sh",
        )
        hdr_dir = root / "crates/selfware-mobile/include"
        src_dir = root / "crates/selfware-mobile/src"
        hdr_dir.mkdir(parents=True, exist_ok=True)
        src_dir.mkdir(parents=True, exist_ok=True)
        (root / "crates/selfware-mobile/Cargo.toml").write_text("[package]\nname = 'selfware-mobile'\n")
        (hdr_dir / "selfware_mobile.h").write_text("void sw_mobile_init(void);\n")
        (src_dir / "lib.rs").write_text("pub fn init() {}\n")

        ios_app = root / "mobile/ios/SelfwareSubstrateApp"
        ios_app.mkdir(parents=True, exist_ok=True)
        (ios_app / "project.yml").write_text("name: SelfwareSubstrate\n")

        android_app = root / "mobile/android/SelfwareSubstrate/app"
        android_app.mkdir(parents=True, exist_ok=True)

        bin_dir = root / "bin"
        bin_dir.mkdir(parents=True, exist_ok=True)
        _write_exec(
            bin_dir / "uname",
            "#!/bin/bash\nif [ \"${1:-}\" = \"-s\" ]; then echo Darwin; else echo arm64; fi\n",
        )
        _write_exec(bin_dir / "sleep", "#!/bin/bash\nexit 0\n")
        _write_exec(bin_dir / "git", "#!/bin/bash\necho deadbeefcafe\n")
        return scripts_dir / "mobile_simulator_validation.sh", bin_dir

    def test_mobile_validation_ios_s1_refuses_failed_or_stale_cargo_build_and_preserves_preexisting_xcframework(self):
        with tempfile.TemporaryDirectory(prefix="slice10_mob_ios_s1_") as tmp:
            root = Path(tmp)
            script_path, bin_dir = self._setup_hermetic_mobile_repo(root)
            target_dir = root / "cargo_target"
            lib_dir = target_dir / "aarch64-apple-ios-sim/release"
            lib_dir.mkdir(parents=True, exist_ok=True)
            stale_lib = lib_dir / "libselfware_mobile.a"
            stale_lib.write_bytes(b"!<arch>\nstale_archive")

            _write_exec(
                bin_dir / "rustup",
                "#!/bin/bash\necho aarch64-apple-ios-sim\n",
            )
            _write_exec(
                bin_dir / "xcrun",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"simctl\" ] && [ \"${2:-}\" = \"help\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"simctl\" ] && [ \"${2:-}\" = \"list\" ]; then\n"
                "  echo '{\"devices\":{\"com.apple.CoreSimulator.SimRuntime.iOS-18-0\":[{\"udid\":\"SIM-1\",\"name\":\"iPhone 17 Pro\",\"isAvailable\":true,\"state\":\"Booted\"}]}}'\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "xcodebuild",
                "#!/bin/bash\n"
                "echo \"$*\" >> \"$STATE_DIR/xcodebuild.log\"\n"
                "if [ \"${1:-}\" = \"-version\" ]; then echo 'Xcode 16.2'; exit 0; fi\n"
                "if [ \"${1:-}\" = \"-create-xcframework\" ]; then\n"
                "  out=\"\"\n"
                "  while [ $# -gt 0 ]; do\n"
                "    if [ \"$1\" = \"-output\" ]; then out=\"$2\"; shift 2; else shift; fi\n"
                "  done\n"
                "  mkdir -p \"$out\"\n"
                "  echo '<plist>NEW_XCFW</plist>' > \"$out/Info.plist\"\n"
                "  exit 0\n"
                "fi\n"
                "exit 1\n",
            )
            _write_exec(
                bin_dir / "xcodegen",
                "#!/bin/bash\n"
                "if [ \"${XCODEGEN_FAIL:-0}\" = \"1\" ]; then exit 1; fi\n"
                "proj=\"\"\n"
                "prev=\"\"\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$prev\" = \"--project\" ]; then proj=\"$a\"; fi\n"
                "  prev=\"$a\"\n"
                "done\n"
                "mkdir -p \"$proj/SelfwareSubstrate.xcodeproj\"\n"
                "echo '// pbxproj' > \"$proj/SelfwareSubstrate.xcodeproj/project.pbxproj\"\n"
                "cat \"$proj/Frameworks/SelfwareCore.xcframework/Info.plist\" > \"$STATE_DIR/staged_during_xcodegen.txt\"\n"
                "exit 0\n",
            )

            def _base_env() -> dict[str, str]:
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["CARGO_TARGET_DIR"] = str(target_dir)
                env["ANDROID_HOME"] = str(root / "no_android")
                env["STATE_DIR"] = str(root)
                return env

            # 1a. Issue 1: cargo build exits 1 while libselfware_mobile.a already exists -> MUST FAIL and NOT package
            _write_exec(bin_dir / "cargo", "#!/bin/bash\nexit 1\n")
            art_1a = root / "art_1a"
            res_1a = subprocess.run(
                ["bash", str(script_path), "--ios", "--artifacts-dir", str(art_1a)],
                env=_base_env(),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_1a.returncode, 0)
            rep_1a = json.loads((art_1a / "mobile_validation_report.json").read_text())
            s1_1a = next(s for s in rep_1a["stages"] if s["id"] == "ios.s1")
            self.assertEqual(s1_1a["status"], "FAIL")
            xb_log = (root / "xcodebuild.log").read_text() if (root / "xcodebuild.log").exists() else ""
            self.assertNotIn("-create-xcframework", xb_log)

            # 1b. Issue 1: cargo build exits 0 without updating an archive older than crate sources -> MUST FAIL
            os.utime(stale_lib, (946684800, 946684800))  # year 2000 < crate Cargo.toml mtime
            _write_exec(bin_dir / "cargo", "#!/bin/bash\nexit 0\n")
            art_1b = root / "art_1b"
            res_1b = subprocess.run(
                ["bash", str(script_path), "--ios", "--artifacts-dir", str(art_1b)],
                env=_base_env(),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_1b.returncode, 0)
            rep_1b = json.loads((art_1b / "mobile_validation_report.json").read_text())
            self.assertEqual(next(s for s in rep_1b["stages"] if s["id"] == "ios.s1")["status"], "FAIL")

            # 2a. Issue 2: Pre-existing SelfwareCore.xcframework is restored when xcodegen fails
            pre_xcfw = root / "mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework"
            pre_xcfw.mkdir(parents=True, exist_ok=True)
            (pre_xcfw / "Info.plist").write_text("PREEXISTING_SENTINEL\n")

            new_xcfw = root / "prebuilt_new/SelfwareCore.xcframework"
            new_xcfw.mkdir(parents=True, exist_ok=True)
            (new_xcfw / "Info.plist").write_text("NEW_STAGED_PAYLOAD\n")

            env_fail_xg = _base_env()
            env_fail_xg["XCODEGEN_FAIL"] = "1"
            art_2a = root / "art_2a"
            res_2a = subprocess.run(
                ["bash", str(script_path), "--ios", "--xcframework", str(new_xcfw), "--artifacts-dir", str(art_2a)],
                env=env_fail_xg,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_2a.returncode, 0)
            rep_2a = json.loads((art_2a / "mobile_validation_report.json").read_text())
            self.assertEqual(next(s for s in rep_2a["stages"] if s["id"] == "ios.s1")["status"], "FAIL")
            self.assertTrue((pre_xcfw / "Info.plist").is_file())
            self.assertEqual((pre_xcfw / "Info.plist").read_text(), "PREEXISTING_SENTINEL\n")

            # 2b. Issue 2: Passing xcodegen swaps new xcframework in during run and restores pre-existing on cleanup
            art_2b = root / "art_2b"
            subprocess.run(
                ["bash", str(script_path), "--ios", "--xcframework", str(new_xcfw), "--artifacts-dir", str(art_2b)],
                env=_base_env(),
                capture_output=True,
                text=True,
                check=False,
            )
            rep_2b = json.loads((art_2b / "mobile_validation_report.json").read_text())
            self.assertEqual(next(s for s in rep_2b["stages"] if s["id"] == "ios.s1")["status"], "PASS")
            self.assertEqual((root / "staged_during_xcodegen.txt").read_text(), "NEW_STAGED_PAYLOAD\n")
            self.assertEqual((pre_xcfw / "Info.plist").read_text(), "PREEXISTING_SENTINEL\n")

    def test_mobile_validation_ios_s2_requires_nonzero_xctest_summary_and_s3_physical_liveness(self):
        with tempfile.TemporaryDirectory(prefix="slice10_mob_ios_s2_s3_") as tmp:
            root = Path(tmp)
            script_path, bin_dir = self._setup_hermetic_mobile_repo(root)
            new_xcfw = root / "prebuilt/SelfwareCore.xcframework"
            new_xcfw.mkdir(parents=True, exist_ok=True)
            (new_xcfw / "Info.plist").write_text("<plist>OK</plist>\n")

            _write_exec(
                bin_dir / "xcodegen",
                "#!/bin/bash\n"
                "proj=\"\"\n"
                "prev=\"\"\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$prev\" = \"--project\" ]; then proj=\"$a\"; fi\n"
                "  prev=\"$a\"\n"
                "done\n"
                "mkdir -p \"$proj/SelfwareSubstrate.xcodeproj\"\n"
                "echo '// pbxproj' > \"$proj/SelfwareSubstrate.xcodeproj/project.pbxproj\"\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "xcodebuild",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"-version\" ]; then echo 'Xcode 16.2'; exit 0; fi\n"
                "for arg in \"$@\"; do\n"
                "  if [ \"$arg\" = \"-list\" ]; then\n"
                "    echo '{\"project\":{\"targets\":[\"SelfwareSubstrate\",\"SelfwareSubstrateTests\"]}}'\n"
                "    exit 0\n"
                "  fi\n"
                "done\n"
                "dd=\"\"\n"
                "prev=\"\"\n"
                "for arg in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-derivedDataPath\" ]; then dd=\"$arg\"; fi\n"
                "  prev=\"$arg\"\n"
                "done\n"
                "if [ -n \"$dd\" ]; then\n"
                "  mkdir -p \"$dd/Build/Products/Debug-iphonesimulator/SelfwareSubstrate.app\"\n"
                "  mkdir -p \"$dd/Build/Products/Debug-iphoneos/SelfwareSubstrate.app\"\n"
                "fi\n"
                "if [ \"${XCTEST_MODE:-none}\" = \"pass\" ]; then\n"
                "  echo \"Test Suite 'Selected tests' passed at 2026-12-15\"\n"
                "  echo \"     Executed 6 tests, with 0 failures (0 unexpected) in 0.42 seconds\"\n"
                "elif [ \"${XCTEST_MODE:-none}\" = \"zero\" ]; then\n"
                "  echo \"Executed 0 tests, with 0 failures in 0.00 seconds\"\n"
                "else\n"
                "  echo \"Build succeeded without running any XCTest bundle\"\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "xcrun",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"simctl\" ] && [ \"${2:-}\" = \"help\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"simctl\" ] && [ \"${2:-}\" = \"list\" ]; then\n"
                "  echo '{\"devices\":{\"com.apple.CoreSimulator.SimRuntime.iOS-18-0\":[{\"udid\":\"SIM-1\",\"name\":\"iPhone 17 Pro\",\"isAvailable\":true,\"state\":\"Booted\"}]}}'\n"
                "  exit 0\n"
                "fi\n"
                "if [ \"${1:-}\" = \"simctl\" ] && [ \"${2:-}\" = \"bootstatus\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"xctrace\" ] && [ \"${2:-}\" = \"list\" ]; then\n"
                "  printf '== Devices ==\\nTest iPhone (PHYS-UDID-1)\\n== Simulators ==\\n'\n"
                "  exit 0\n"
                "fi\n"
                "if [ \"${1:-}\" = \"devicectl\" ] && [ \"${2:-}\" = \"device\" ] && [ \"${3:-}\" = \"install\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"devicectl\" ] && [ \"${2:-}\" = \"device\" ] && [ \"${3:-}\" = \"process\" ]; then\n"
                "  echo 'Launched application with design.selfware.substrate (PID: 4242)'\n"
                "  exit 0\n"
                "fi\n"
                "if [ \"${1:-}\" = \"devicectl\" ] && [ \"${2:-}\" = \"device\" ] && [ \"${3:-}\" = \"info\" ] && [ \"${4:-}\" = \"processes\" ]; then\n"
                "  if [ \"${DEVICE_PROC_ALIVE:-0}\" = \"1\" ]; then\n"
                "    echo '4242   /private/var/containers/Bundle/Application/UUID/SelfwareSubstrate.app/SelfwareSubstrate'\n"
                "  else\n"
                "    echo '1      /sbin/launchd'\n"
                "  fi\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )

            def _run(extra_args: list[str], extra_env: dict[str, str], tag: str) -> tuple[int, dict]:
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["ANDROID_HOME"] = str(root / "no_android")
                env.update(extra_env)
                art = root / f"art_{tag}"
                proc = subprocess.run(
                    ["bash", str(script_path), "--ios", "--xcframework", str(new_xcfw), "--artifacts-dir", str(art), *extra_args],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                return proc.returncode, json.loads((art / "mobile_validation_report.json").read_text())

            # Issue 3a: No XCTest summary parsed -> ios.s2 MUST be FAIL and ios.s3 MUST be SKIP
            rc_none, rep_none = _run([], {"XCTEST_MODE": "none"}, "s2_none")
            self.assertNotEqual(rc_none, 0)
            self.assertEqual(next(s for s in rep_none["stages"] if s["id"] == "ios.s2")["status"], "FAIL")
            self.assertEqual(next(s for s in rep_none["stages"] if s["id"] == "ios.s3")["status"], "SKIP")

            # Issue 3b: `Executed 0 tests, with 0 failures` -> ios.s2 MUST be FAIL
            rc_zero, rep_zero = _run([], {"XCTEST_MODE": "zero"}, "s2_zero")
            self.assertNotEqual(rc_zero, 0)
            self.assertEqual(next(s for s in rep_zero["stages"] if s["id"] == "ios.s2")["status"], "FAIL")

            # Issue 4a: Physical device process crashed within 4s -> ios.s3 MUST be FAIL
            rc_crash, rep_crash = _run(
                ["--ios-udid", "PHYS-UDID-1"],
                {"XCTEST_MODE": "pass", "DEVICE_PROC_ALIVE": "0"},
                "s3_phys_crash",
            )
            self.assertNotEqual(rc_crash, 0)
            self.assertEqual(next(s for s in rep_crash["stages"] if s["id"] == "ios.s2")["status"], "PASS")
            self.assertEqual(next(s for s in rep_crash["stages"] if s["id"] == "ios.s3")["status"], "FAIL")

            # Issue 4b: Physical device process alive after 4s, screenshot unmeasured -> ios.s3 MUST be SKIP (not PASS!) and exit non-zero by default
            rc_alive, rep_alive = _run(
                ["--ios-udid", "PHYS-UDID-1"],
                {"XCTEST_MODE": "pass", "DEVICE_PROC_ALIVE": "1"},
                "s3_phys_alive",
            )
            self.assertNotEqual(rc_alive, 0)
            s3_alive = next(s for s in rep_alive["stages"] if s["id"] == "ios.s3")
            self.assertEqual(s3_alive["status"], "SKIP")
            self.assertIn("unmeasured", s3_alive["details"])

            # Under --strict, the physical-device unmeasured screenshot SKIP fails closed non-zero
            rc_strict, _ = _run(
                ["--ios-udid", "PHYS-UDID-1", "--strict"],
                {"XCTEST_MODE": "pass", "DEVICE_PROC_ALIVE": "1"},
                "s3_phys_strict",
            )
            self.assertNotEqual(rc_strict, 0)

    def test_mobile_validation_android_s1_records_skip_when_either_half_unmeasured(self):
        with tempfile.TemporaryDirectory(prefix="slice10_mob_android_s1_") as tmp:
            root = Path(tmp)
            script_path, bin_dir = self._setup_hermetic_mobile_repo(root)

            valid_apk = root / "valid.apk"
            with zipfile.ZipFile(valid_apk, "w") as zf:
                zf.writestr("lib/arm64-v8a/libselfware_mobile.so", b"ELF_CORE")
                zf.writestr("lib/arm64-v8a/libselfware_mobile_jni.so", b"ELF_JNI")

            sdk_with_35 = root / "sdk_with_35"
            (sdk_with_35 / "platforms/android-35").mkdir(parents=True, exist_ok=True)
            sdk_no_35 = root / "sdk_no_35"
            sdk_no_35.mkdir(parents=True, exist_ok=True)

            _write_exec(
                bin_dir / "gradle",
                "#!/bin/bash\n"
                "mkdir -p app/build/test-results/testDebugUnitTest\n"
                "cat > app/build/test-results/testDebugUnitTest/TEST-MockUnitTest.xml <<'XML'\n"
                "<testsuite name=\"design.selfware.substrate.MockUnitTest\" tests=\"3\" failures=\"0\" errors=\"0\" skipped=\"0\"></testsuite>\n"
                "XML\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "adb",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"devices\" ]; then printf 'List of devices attached\\n\\n'; exit 0; fi\n"
                "if [ \"${1:-}\" = \"version\" ]; then echo 'Android Debug Bridge version 1.0.41'; exit 0; fi\n"
                "exit 0\n",
            )
            # Ensure cargo-ndk and emulator are absent so S2 skips cleanly and S1 tests local no-NDK vs --apk paths
            for tool in ("bash", "sh", "env", "mktemp", "python3", "unzip", "awk", "grep", "sed", "tr", "find", "sort", "tail", "mkdir", "rm", "cp", "mv", "cat", "dirname", "basename", "rmdir", "touch", "chmod"):
                real_tool = shutil.which(tool)
                if real_tool and not (bin_dir / tool).exists():
                    (bin_dir / tool).symlink_to(real_tool)

            def _run_android(sdk_dir: Path, extra_args: list[str], tag: str) -> tuple[int, dict]:
                env = os.environ.copy()
                env["PATH"] = str(bin_dir)
                env["HOME"] = str(root / "empty_home")
                env["ANDROID_HOME"] = str(sdk_dir)
                env["ANDROID_SDK_ROOT"] = str(sdk_dir)
                env.pop("ANDROID_NDK_HOME", None)
                art = root / f"art_{tag}"
                proc = subprocess.run(
                    ["bash", str(script_path), "--android", "--artifacts-dir", str(art), *extra_args],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                return proc.returncode, json.loads((art / "mobile_validation_report.json").read_text())

            # 5a: Unit tests pass, no --apk and no NDK -> android.s1 MUST be SKIP (not PASS!) and exit non-zero
            rc_unit_only, rep_unit_only = _run_android(sdk_with_35, [], "unit_only")
            self.assertNotEqual(rc_unit_only, 0)
            self.assertEqual(next(s for s in rep_unit_only["stages"] if s["id"] == "android.s1")["status"], "SKIP")

            # 5b: --apk verified, SDK 35 absent (unit tests skipped) -> android.s1 MUST be SKIP (not PASS!) and exit non-zero
            rc_apk_only, rep_apk_only = _run_android(sdk_no_35, ["--apk", str(valid_apk)], "apk_only")
            self.assertNotEqual(rc_apk_only, 0)
            self.assertEqual(next(s for s in rep_apk_only["stages"] if s["id"] == "android.s1")["status"], "SKIP")
            rc_apk_strict, _ = _run_android(sdk_no_35, ["--apk", str(valid_apk), "--strict"], "apk_strict")
            self.assertNotEqual(rc_apk_strict, 0)

            # 5c: BOTH unit tests pass AND --apk native libs verified -> android.s1 is PASS (while unattached android.s2/s3 SKIP keeps overall rc non-zero)
            rc_both, rep_both = _run_android(sdk_with_35, ["--apk", str(valid_apk)], "both")
            self.assertNotEqual(rc_both, 0)
            self.assertEqual(next(s for s in rep_both["stages"] if s["id"] == "android.s1")["status"], "PASS")

    def test_docker_os_matrix_rejects_symlink_receipt_dir_and_ancestors_without_chmod_follow(self):
        with tempfile.TemporaryDirectory(prefix="slice10_os_matrix_") as tmp:
            root = Path(tmp)
            (root / "tests").mkdir()
            (root / "scripts").mkdir()
            shutil.copy2(REPO_ROOT / "tests/run_docker_os_matrix.sh", root / "tests/run_docker_os_matrix.sh")
            shutil.copy2(REPO_ROOT / "scripts/container_runtime.sh", root / "scripts/container_runtime.sh")
            (root / "tests/Dockerfile.os-matrix").write_text("FROM scratch\n")

            bin_dir = root / "bin"
            bin_dir.mkdir()
            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"info\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"build\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"run\" ]; then\n"
                "  vol=\"\"\n"
                "  prev=\"\"\n"
                "  for a in \"$@\"; do\n"
                "    if [ \"$prev\" = \"-v\" ]; then vol=\"${a%%:*}\"; fi\n"
                "    prev=\"$a\"\n"
                "  done\n"
                "  echo '{\"binary_linkage\":{\"libc_family\":\"musl\"},\"summary\":{\"passed\":4,\"total\":4,\"duration_ms\":12}}' > \"$vol/alpine-3.21.json\"\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )
            env = os.environ.copy()
            env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
            env["SELFWARE_CONTAINER_RUNTIME"] = "docker"

            victim = root / "victim_dir"
            victim.mkdir()
            victim.chmod(0o700)
            sym_receipt = root / "sym_receipt"
            sym_receipt.symlink_to(victim, target_is_directory=True)

            # 1. Direct symlink, trailing-slash symlink, and nested child under symlink ancestor must ALL fail non-zero
            for bad_arg in (str(sym_receipt), f"{sym_receipt}/", str(sym_receipt / "nested" / "receipts")):
                res = subprocess.run(
                    ["bash", str(root / "tests/run_docker_os_matrix.sh"), "--os", "alpine-3.21", "--receipt-dir", bad_arg],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(res.returncode, 0, f"expected failure for --receipt-dir {bad_arg!r}")
                self.assertEqual(stat.S_IMODE(os.lstat(victim).st_mode), 0o700)
                self.assertFalse((victim / "nested").exists())

            # 2. Real non-symlink receipt directory succeeds and gets mode 0777
            real_receipt = root / "real_receipts"
            real_receipt.mkdir()
            real_receipt.chmod(0o700)
            res_ok = subprocess.run(
                ["bash", str(root / "tests/run_docker_os_matrix.sh"), "--os", "alpine-3.21", "--receipt-dir", str(real_receipt)],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res_ok.returncode, 0, res_ok.stderr)
            self.assertEqual(stat.S_IMODE(os.lstat(real_receipt).st_mode), 0o777)
            self.assertTrue((real_receipt / "alpine-3.21.json").is_file())

    def test_swebench_eval_fails_on_bad_download_empty_dataset_or_missing_results(self):
        with tempfile.TemporaryDirectory(prefix="slice10_swebench_") as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            data_dir = root / "data_swebench"
            eval_stub = root / "eval_stub.sh"

            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\nif [ \"${1:-}\" = \"ps\" ]; then exit 0; fi\nexit 0\n",
            )
            _write_exec(
                bin_dir / "curl",
                "#!/bin/bash\n"
                "out=\"\"\n"
                "prev=\"\"\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi\n"
                "  prev=\"$a\"\n"
                "done\n"
                "if [ -z \"$out\" ]; then exit 0; fi\n"  # probe_endpoint
                "if [ \"${CURL_DATASET_MODE:-fail}\" = \"fail\" ]; then exit 22; fi\n"
                "if [ \"${CURL_DATASET_MODE:-}\" = \"empty\" ]; then echo '[]' > \"$out\"; exit 0; fi\n"
                "echo '[{\"instance_id\":\"django__django-1\",\"repo\":\"django/django\"}]' > \"$out\"\n"
                "exit 0\n",
            )
            _write_exec(
                eval_stub,
                "#!/bin/bash\n"
                "out=\"\"\n"
                "prev=\"\"\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$prev\" = \"--output\" ]; then out=\"$a\"; fi\n"
                "  prev=\"$a\"\n"
                "done\n"
                "if [ \"${EVAL_STUB_MODE:-missing}\" = \"empty_results\" ]; then\n"
                "  echo '{\"tasks_total\":0,\"tasks_passed\":0,\"results\":[]}' > \"$out/report.json\"\n"
                "elif [ \"${EVAL_STUB_MODE:-missing}\" = \"valid\" ]; then\n"
                "  echo '{\"tasks_total\":1,\"tasks_passed\":1,\"avg_score\":1.0,\"results\":[{\"task_id\":\"django__django-1\",\"success\":true}]}' > \"$out/report.json\"\n"
                "fi\n"
                "exit 0\n",
            )

            def _run_swe(mode_curl: str, mode_eval: str, tag: str) -> tuple[subprocess.CompletedProcess, Path]:
                out_dir = root / f"results_{tag}"
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
                env["SWEBENCH_DATA_DIR"] = str(data_dir)
                env["SWEBENCH_EVAL_BIN"] = str(eval_stub)
                env["CURL_DATASET_MODE"] = mode_curl
                env["EVAL_STUB_MODE"] = mode_eval
                proc = subprocess.run(
                    ["bash", str(REPO_ROOT / "scripts/swebench_eval.sh"), "--dataset", "verified", "--output", str(out_dir)],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                return proc, out_dir

            # 7a: curl fails -> non-zero exit, no `[]` placeholder in verified.json or lite.json, no success banners
            p_fail, out_fail = _run_swe("fail", "valid", "curl_fail")
            self.assertNotEqual(p_fail.returncode, 0)
            self.assertFalse((data_dir / "verified.json").exists())
            self.assertFalse((data_dir / "lite.json").exists())
            self.assertNotIn("SWE-bench Evaluation Complete", p_fail.stdout + p_fail.stderr)
            self.assertNotIn("Evaluation completed successfully", p_fail.stdout + p_fail.stderr)

            # 7b: curl returns `[]` -> non-zero exit, temp cleaned up, verified.json not created
            p_empty, _ = _run_swe("empty", "valid", "curl_empty")
            self.assertNotEqual(p_empty.returncode, 0)
            self.assertFalse((data_dir / "verified.json").exists())
            self.assertEqual(list(data_dir.glob("*.tmp.*")), [])
            self.assertNotIn("SWE-bench Evaluation Complete", p_empty.stdout + p_empty.stderr)
            self.assertNotIn("Evaluation completed successfully", p_empty.stdout + p_empty.stderr)

            # 7c: valid `verified.json` downloaded, but evaluator writes no results / 0 tasks -> non-zero, no REPORT.md
            for eval_mode, tag in (("missing", "no_results"), ("empty_results", "zero_tasks")):
                p_no_rep, out_no_rep = _run_swe("valid", eval_mode, tag)
                self.assertTrue((data_dir / "verified.json").is_file())
                self.assertFalse((data_dir / "lite.json").exists())
                self.assertNotEqual(p_no_rep.returncode, 0)
                self.assertFalse((out_no_rep / "REPORT.md").exists())
                self.assertNotIn("SWE-bench Evaluation Complete", p_no_rep.stdout + p_no_rep.stderr)
                self.assertNotIn("Evaluation completed successfully", p_no_rep.stdout + p_no_rep.stderr)

            # 7d: valid dataset + real non-empty evaluation results -> exits 0, creates REPORT.md, prints banners
            p_ok, out_ok = _run_swe("valid", "valid", "real_results")
            self.assertEqual(p_ok.returncode, 0, p_ok.stdout + "\n" + p_ok.stderr)
            self.assertTrue((out_ok / "REPORT.md").is_file())
            self.assertIn("django__django-1", (out_ok / "REPORT.md").read_text())
            self.assertIn("1 / 1", p_ok.stdout)
            self.assertIn("SWE-bench Evaluation Complete", p_ok.stdout)
            self.assertIn("Evaluation completed successfully", p_ok.stdout)

    def test_swebench_eval_rejects_summary_only_json_recomputes_rows_and_fails_on_zero_passed(self):
        with tempfile.TemporaryDirectory(prefix="slice10_73d28c39_swe_") as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            data_dir = root / "data_swebench"
            data_dir.mkdir()
            (data_dir / "verified.json").write_text(
                '[{"instance_id":"django__django-1","repo":"django/django"},'
                '{"instance_id":"django__django-2","repo":"django/django"}]\n'
            )
            eval_stub = root / "eval_stub.sh"

            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\nif [ \"${1:-}\" = \"ps\" ]; then exit 0; fi\nexit 0\n",
            )
            _write_exec(bin_dir / "curl", "#!/bin/bash\nexit 0\n")
            _write_exec(
                eval_stub,
                "#!/bin/bash\n"
                "out=\"\"\n"
                "prev=\"\"\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$prev\" = \"--output\" ]; then out=\"$a\"; fi\n"
                "  prev=\"$a\"\n"
                "done\n"
                "case \"${EVAL_STUB_MODE:-}\" in\n"
                "  summary_only)\n"
                "    echo '{\"tasks_total\":5,\"tasks_passed\":5,\"summary\":{\"total_tasks\":5,\"resolved\":5}}' > \"$out/report.json\"\n"
                "    ;;\n"
                "  inflated_zero_pass)\n"
                "    echo '{\"tasks_total\":5,\"tasks_passed\":5,\"results\":[{\"task_id\":\"t1\",\"success\":false},{\"task_id\":\"t2\",\"resolved\":false}]}' > \"$out/report.json\"\n"
                "    ;;\n"
                "  inflated_one_of_two)\n"
                "    echo '{\"tasks_total\":99,\"tasks_passed\":99,\"results\":[{\"task_id\":\"t1\",\"success\":true},{\"task_id\":\"t2\",\"success\":false}]}' > \"$out/report.json\"\n"
                "    ;;\n"
                "esac\n"
                "exit 0\n",
            )

            def _run_mode(eval_mode: str) -> tuple[subprocess.CompletedProcess, Path]:
                out_dir = root / f"out_{eval_mode}"
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
                env["SWEBENCH_DATA_DIR"] = str(data_dir)
                env["SWEBENCH_EVAL_BIN"] = str(eval_stub)
                env["EVAL_STUB_MODE"] = eval_mode
                proc = subprocess.run(
                    ["bash", str(REPO_ROOT / "scripts/swebench_eval.sh"), "--dataset", "verified", "--output", str(out_dir)],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                return proc, out_dir

            # 1. Summary-only object without `results` list -> rejected non-zero, no REPORT.md
            p_sum, out_sum = _run_mode("summary_only")
            self.assertNotEqual(p_sum.returncode, 0)
            self.assertFalse((out_sum / "REPORT.md").exists())
            self.assertNotIn("SWE-bench Evaluation Complete", p_sum.stdout + p_sum.stderr)
            self.assertNotIn("Evaluation completed successfully", p_sum.stdout + p_sum.stderr)

            # 2. Inflated summary claiming 5/5 when actual `results` rows have 0/2 passed -> recomputes 0 / 2 and exits 1
            p_zero, out_zero = _run_mode("inflated_zero_pass")
            self.assertNotEqual(p_zero.returncode, 0)
            combined_zero = p_zero.stdout + "\n" + p_zero.stderr
            self.assertIn("0 / 2", combined_zero)
            self.assertNotIn("5 / 5", combined_zero)
            self.assertNotIn("SWE-bench Evaluation Complete", combined_zero)
            self.assertNotIn("Evaluation completed successfully", combined_zero)
            self.assertIn("`0 / 2`", (out_zero / "REPORT.md").read_text())
            self.assertIn("Tasks Passed: 0 / 2", (out_zero / "SUMMARY.txt").read_text())

            # 3. Inflated summary claiming 99/99 when actual `results` rows have 1/2 passed -> prints measured 1 / 2 and exits 0
            p_half, out_half = _run_mode("inflated_one_of_two")
            self.assertEqual(p_half.returncode, 0, p_half.stdout + "\n" + p_half.stderr)
            self.assertIn("1 / 2", p_half.stdout)
            self.assertNotIn("99 / 99", p_half.stdout)
            self.assertIn("`1 / 2`", (out_half / "REPORT.md").read_text())
            self.assertIn("Tasks Passed: 1 / 2", (out_half / "SUMMARY.txt").read_text())
            self.assertIn("SWE-bench Evaluation Complete", p_half.stdout)
            self.assertIn("Evaluation completed successfully", p_half.stdout)

    def test_containment_harness_verifies_lockdown_curl_and_firewall_exit_codes(self):
        containment_text = (REPO_ROOT / "deploy/contained/test-containment.sh").read_text()
        self.assertNotIn("ngrok.app", containment_text)
        self.assertNotIn("e97b8112d15a", containment_text)
        self.assertNotIn("|| echo blocked", containment_text)
        self.assertNotIn("blocked|000", containment_text)
        subprocess.run(["bash", "-n", str(REPO_ROOT / "deploy/contained/test-containment.sh")], check=True)

        with tempfile.TemporaryDirectory(prefix="slice10_73d28c39_contain_") as tmp:
            root = Path(tmp)
            (root / "deploy/contained").mkdir(parents=True)
            (root / "scripts").mkdir(parents=True)
            shutil.copy2(
                REPO_ROOT / "deploy/contained/test-containment.sh",
                root / "deploy/contained/test-containment.sh",
            )
            shutil.copy2(
                REPO_ROOT / "scripts/container_runtime.sh",
                root / "scripts/container_runtime.sh",
            )
            _write_exec(
                root / "deploy/contained/run-contained.sh",
                "#!/bin/bash\n"
                "cmd=\"${1:-}\"\n"
                "echo \"run-contained:$cmd\" >> \"$STATE_DIR/events.log\"\n"
                "case \"$cmd\" in\n"
                "  build) exit \"${STUB_BUILD_RC:-0}\" ;;\n"
                "  lockdown)\n"
                "    rm -f \"$STATE_DIR/unlocked\"\n"
                "    touch \"$STATE_DIR/locked\"\n"
                "    exit \"${STUB_LOCKDOWN_RC:-0}\"\n"
                "    ;;\n"
                "  unlock)\n"
                "    rm -f \"$STATE_DIR/locked\"\n"
                "    touch \"$STATE_DIR/unlocked\"\n"
                "    exit \"${STUB_UNLOCK_RC:-0}\"\n"
                "    ;;\n"
                "  run)\n"
                "    if [ ! -f \"$STATE_DIR/locked\" ] && [ \"${STUB_ALLOW_UNCONTAINED_RUN:-0}\" != \"1\" ]; then\n"
                "      echo 'error: lockdown inactive' >&2\n"
                "      exit 1\n"
                "    fi\n"
                "    shift\n"
                "    task=\"$*\"\n"
                "    if [[ \"$task\" == *\"CapEff\"* ]]; then\n"
                "      echo 'CapEff:\t0000000000000000'\n"
                "      exit 0\n"
                "    fi\n"
                "    if [[ \"$task\" == *\"touch /etc/probe\"* ]]; then\n"
                "      echo 'readonly'\n"
                "      exit 0\n"
                "    fi\n"
                "    if [[ \"$task\" == *\"/work/probe\"* ]]; then\n"
                "      echo \"${STUB_WORK_PROBE_OUT:-work-writable-root-ro}\"\n"
                "      exit 0\n"
                "    fi\n"
                "    if [[ \"$task\" == *\"echo uncontained\"* ]]; then\n"
                "      echo 'uncontained'\n"
                "      exit 0\n"
                "    fi\n"
                "    exit 1\n"
                "    ;;\n"
                "esac\n"
                "exit 1\n",
            )
            bin_dir = root / "bin"
            bin_dir.mkdir()
            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"info\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"run\" ]; then\n"
                "  cmd=\"${!#}\"\n"
                "  echo \"docker-run:$cmd\" >> \"$STATE_DIR/events.log\"\n"
                "  if [[ \"$cmd\" == *\"command -v curl\"* ]]; then\n"
                "    exit \"${STUB_CURL_PREFLIGHT_RC:-0}\"\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"/v1/models\"* ]]; then\n"
                "    printf '%s' \"${STUB_ALLOWED_HTTP:-200}\"\n"
                "    exit \"${STUB_ALLOWED_RC:-0}\"\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"https://1.1.1.1/\"* ]]; then\n"
                "    printf '%s' \"${STUB_EGRESS_HTTPS_HTTP:-000}\"\n"
                "    exit \"${STUB_EGRESS_HTTPS_RC:-28}\"\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"http://example.com/\"* ]]; then\n"
                "    printf '%s' \"${STUB_EGRESS_HTTP_HTTP:-000}\"\n"
                "    exit \"${STUB_EGRESS_HTTP_RC:-7}\"\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\":80/\"* ]] || [[ \"$cmd\" == *\":443/\"* ]]; then\n"
                "    printf '%s' \"${STUB_NON_TARGET_PORT_HTTP:-000}\"\n"
                "    exit \"${STUB_NON_TARGET_PORT_RC:-28}\"\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\":22/\"* ]]; then\n"
                "    printf '%s' \"${STUB_PORT22_HTTP:-000}\"\n"
                "    exit \"${STUB_PORT22_RC:-28}\"\n"
                "  fi\n"
                "  if [[ \"$cmd\" == \"whoami\" ]]; then\n"
                "    echo 'agent'\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"ls -A /work\"* ]]; then\n"
                "    echo '0'\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"allowed_paths\"* ]]; then\n"
                "    echo 'allowed_paths = [\"/work/**\"]'\n"
                "    exit 0\n"
                "  fi\n"
                "fi\n"
                "exit 0\n",
            )

            def _run_containment(extra_env: dict[str, str]) -> tuple[subprocess.CompletedProcess, str]:
                events_file = root / "events.log"
                if events_file.exists():
                    events_file.unlink()
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
                env["STATE_DIR"] = str(root)
                env["ALLOWED_HOST"] = "llm.internal.example"
                env.update(extra_env)
                proc = subprocess.run(
                    ["bash", str(root / "deploy/contained/test-containment.sh")],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                events = events_file.read_text() if events_file.exists() else ""
                return proc, events

            # 1. Failed lockdown aborts immediately without running probes
            p_lock_fail, ev_lock_fail = _run_containment({"STUB_LOCKDOWN_RC": "1"})
            self.assertNotEqual(p_lock_fail.returncode, 0)
            self.assertNotIn("docker-run:", ev_lock_fail)

            # 2. Missing curl in container (exit 127) fails preflight immediately and unlocks
            p_no_curl, ev_no_curl = _run_containment({"STUB_CURL_PREFLIGHT_RC": "127"})
            self.assertNotEqual(p_no_curl.returncode, 0)
            self.assertIn("run-contained:unlock", ev_no_curl)
            self.assertNotIn("https://1.1.1.1/", ev_no_curl)

            # 3. DNS failure (curl exit 6 + HTTP 000) MUST FAIL (not pass as blocked)
            p_dns, _ = _run_containment({"STUB_EGRESS_HTTP_RC": "6", "STUB_EGRESS_HTTP_HTTP": "000"})
            self.assertNotEqual(p_dns.returncode, 0)
            self.assertIn("FAIL  arbitrary HTTP egress blocked", p_dns.stdout)

            # 4. Egress leak (curl exit 0 + HTTP 200, or timeout 28 after receiving HTTP 200) MUST FAIL
            for leak_env in (
                {"STUB_EGRESS_HTTPS_RC": "0", "STUB_EGRESS_HTTPS_HTTP": "200"},
                {"STUB_EGRESS_HTTPS_RC": "28", "STUB_EGRESS_HTTPS_HTTP": "200"},
            ):
                p_leak, _ = _run_containment(leak_env)
                self.assertNotEqual(p_leak.returncode, 0)
                self.assertIn("FAIL  arbitrary HTTPS egress blocked", p_leak.stdout)

            # 5. Non-target port leak on allowed host (e.g. port 80 reachable when endpoint is 443) MUST FAIL
            p_port_leak, _ = _run_containment(
                {"STUB_NON_TARGET_PORT_RC": "0", "STUB_NON_TARGET_PORT_HTTP": "200"}
            )
            self.assertNotEqual(p_port_leak.returncode, 0)
            self.assertIn("FAIL  non-target port 80 on allowed host blocked", p_port_leak.stdout)

            # 6. Unwritable /work inside --read-only container MUST FAIL
            p_work_ro, _ = _run_containment({"STUB_WORK_PROBE_OUT": "work-readonly"})
            self.assertNotEqual(p_work_ro.returncode, 0)
            self.assertIn("FAIL  bounded /work writable while / read-only", p_work_ro.stdout)

            # 6b. If `run-contained.sh run` fails to refuse execution after `unlock`, probe 12 MUST FAIL
            p_uncontained, _ = _run_containment({"STUB_ALLOW_UNCONTAINED_RUN": "1"})
            self.assertNotEqual(p_uncontained.returncode, 0)
            self.assertIn("FAIL  uncontained run refused when lockdown inactive", p_uncontained.stdout)

            # 7. All 12 probes pass with firewall-blocked codes (28 / 7 / 56) + writable /work + post-unlock refusal -> exits 0
            p_pass, ev_pass = _run_containment(
                {
                    "STUB_EGRESS_HTTPS_RC": "28",
                    "STUB_EGRESS_HTTPS_HTTP": "000",
                    "STUB_EGRESS_HTTP_RC": "56",
                    "STUB_EGRESS_HTTP_HTTP": "000",
                    "STUB_NON_TARGET_PORT_RC": "28",
                    "STUB_NON_TARGET_PORT_HTTP": "000",
                    "STUB_PORT22_RC": "7",
                    "STUB_PORT22_HTTP": "000",
                }
            )
            self.assertEqual(p_pass.returncode, 0, p_pass.stdout + "\n" + p_pass.stderr)
            self.assertIn("12/12 passed, 0 failed", p_pass.stdout)
            self.assertIn("run-contained:unlock", ev_pass)

    def test_docker_os_matrix_refuses_hardlinked_receipt_file_and_firmlink_child_symlinks(self):
        # Verify on macOS firmlink paths (/tmp/... or /var/...) that child symlinks and hardlinked receipt files are refused
        with tempfile.TemporaryDirectory(dir="/tmp", prefix="slice10_73d28c39_os_firmlink_") as tmp:
            # Explicitly pass the `/tmp/...` firmlink spelling rather than `/private/tmp/...`
            tmp_firmlink_root = Path("/tmp") / Path(tmp).name
            (tmp_firmlink_root / "tests").mkdir()
            (tmp_firmlink_root / "scripts").mkdir()
            shutil.copy2(
                REPO_ROOT / "tests/run_docker_os_matrix.sh",
                tmp_firmlink_root / "tests/run_docker_os_matrix.sh",
            )
            shutil.copy2(
                REPO_ROOT / "scripts/container_runtime.sh",
                tmp_firmlink_root / "scripts/container_runtime.sh",
            )
            (tmp_firmlink_root / "tests/Dockerfile.os-matrix").write_text("FROM scratch\n")

            bin_dir = tmp_firmlink_root / "bin"
            bin_dir.mkdir()
            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"info\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"build\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"run\" ]; then\n"
                "  vol=\"\"\n"
                "  prev=\"\"\n"
                "  for a in \"$@\"; do\n"
                "    if [ \"$prev\" = \"-v\" ]; then vol=\"${a%%:*}\"; fi\n"
                "    prev=\"$a\"\n"
                "  done\n"
                "  if [ \"${LEAVE_HARDLINK:-0}\" != \"1\" ]; then\n"
                "    echo '{\"binary_linkage\":{\"libc_family\":\"musl\"},\"summary\":{\"passed\":4,\"total\":4,\"duration_ms\":12}}' > \"$vol/alpine-3.21.json\"\n"
                "  fi\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )

            env = os.environ.copy()
            env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
            env["SELFWARE_CONTAINER_RUNTIME"] = "docker"

            # 1. Symlink child beneath `/tmp/...` firmlink -> refused via `/private/tmp/...` lstat walk
            victim = tmp_firmlink_root / "victim"
            victim.mkdir()
            victim.chmod(0o700)
            sym_sub = tmp_firmlink_root / "sym_sub"
            sym_sub.symlink_to(victim, target_is_directory=True)

            res_sym = subprocess.run(
                [
                    "bash",
                    str(tmp_firmlink_root / "tests/run_docker_os_matrix.sh"),
                    "--os",
                    "alpine-3.21",
                    "--receipt-dir",
                    str(sym_sub / "receipts"),
                ],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_sym.returncode, 0)
            self.assertEqual(stat.S_IMODE(os.lstat(victim).st_mode), 0o700)
            self.assertFalse((victim / "receipts").exists())

            # 2. Hardlinked pre-existing `alpine-3.21.json` in receipt dir -> refused by `unlink_receipt_file_nofollow`
            real_receipt = tmp_firmlink_root / "real_receipt"
            real_receipt.mkdir()
            protected_json = tmp_firmlink_root / "protected.json"
            protected_json.write_text('{"protected":true}\n')
            os.link(protected_json, real_receipt / "alpine-3.21.json")

            env_hl = dict(env)
            env_hl["LEAVE_HARDLINK"] = "1"
            res_hl = subprocess.run(
                [
                    "bash",
                    str(tmp_firmlink_root / "tests/run_docker_os_matrix.sh"),
                    "--os",
                    "alpine-3.21",
                    "--receipt-dir",
                    str(real_receipt),
                ],
                env=env_hl,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_hl.returncode, 0)
            self.assertEqual(os.lstat(protected_json).st_nlink, 2)

    def test_contained_verify_lockdown_recursively_verifies_or_rejects_custom_chain_jumps(self):
        with tempfile.TemporaryDirectory(prefix="slice10_custom_chains_") as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            docker_log = root / "docker.log"
            chains_dir = root / "chains"
            chains_dir.mkdir()

            _write_exec(
                bin_dir / "sudo",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"-S\" ]; then shift; fi\n"
                "if [ \"${1:-}\" = \"-p\" ]; then shift 2; fi\n"
                "tool=\"${1:-}\"\n"
                "op=\"${2:-}\"\n"
                "chain=\"${3:-}\"\n"
                "if [ \"$tool\" = \"iptables\" ] && [ \"$op\" = \"-S\" ] && [ -n \"$chain\" ]; then\n"
                "  f=\"$STATE_DIR/chains/v4_${chain}.chain\"\n"
                "  [ -f \"$f\" ] || exit 1\n"
                "  cat \"$f\"\n"
                "  exit 0\n"
                "fi\n"
                "if [ \"$tool\" = \"ip6tables\" ] && [ \"$op\" = \"-S\" ] && [ -n \"$chain\" ]; then\n"
                "  f=\"$STATE_DIR/chains/v6_${chain}.chain\"\n"
                "  [ -f \"$f\" ] || exit 1\n"
                "  cat \"$f\"\n"
                "  exit 0\n"
                "fi\n"
                "exit 1\n",
            )
            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\n"
                "echo \"$*\" >> \"$STATE_DIR/docker.log\"\n"
                "if [ \"${1:-}\" = \"network\" ] && [ \"${2:-}\" = \"inspect\" ]; then\n"
                "  if [ \"${3:-}\" = \"--format\" ]; then\n"
                "    case \"${4:-}\" in\n"
                "      *EnableIPv6*) printf '%s\\n' \"${MOCK_IPV6_ENABLED:-false}\" ;;\n"
                "      *Subnet*)\n"
                "        printf '%s\\n' '172.29.0.0/24'\n"
                "        [ \"${MOCK_IPV6_ENABLED:-false}\" = \"true\" ] && printf '%s\\n' 'fd00:dead:beef::/64'\n"
                "        exit 0\n"
                "        ;;\n"
                "    esac\n"
                "  fi\n"
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(bin_dir / "dig", "#!/bin/bash\necho '203.0.113.10'\n")

            tag = "selfware-contained:contained-egress"
            good_accept = (
                f'-A DOCKER-USER -s 172.29.0.0/24 -d 203.0.113.10/32 -p tcp -m tcp --dport 8443 '
                f'-m comment --comment "{tag}" -j ACCEPT'
            )
            good_drop = f'-A DOCKER-USER -s 172.29.0.0/24 -m comment --comment "{tag}" -j DROP'
            good_v6_drop = f'-A DOCKER-USER -s fd00:dead:beef::/64 -m comment --comment "{tag}" -j DROP'

            def _run_case(
                v4_chains: dict[str, list[str]],
                *,
                ipv6_enabled: bool = False,
                v6_chains=None,
            ) -> subprocess.CompletedProcess:
                if docker_log.exists():
                    docker_log.unlink()
                for old in chains_dir.glob("*.chain"):
                    old.unlink()
                for cname, rules in v4_chains.items():
                    (chains_dir / f"v4_{cname}.chain").write_text(
                        "\n".join([f"-N {cname}", *rules]) + "\n"
                    )
                for cname, rules in (v6_chains or {"DOCKER-USER": ["-A DOCKER-USER -j RETURN"]}).items():
                    (chains_dir / f"v6_{cname}.chain").write_text(
                        "\n".join([f"-N {cname}", *rules]) + "\n"
                    )
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["STATE_DIR"] = str(root)
                env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
                env["SELFWARE_ENDPOINT"] = "https://llm.example.com:8443/v1"
                env["MOCK_IPV6_ENABLED"] = "true" if ipv6_enabled else "false"
                env.pop("ALLOWED_HOST", None)
                env.pop("ALLOWED_PORT", None)
                return subprocess.run(
                    ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo probe"],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )

            def _assert_rejected(res: subprocess.CompletedProcess, label: str) -> None:
                self.assertNotEqual(res.returncode, 0, f"expected fail-closed for {label}: {res.stdout}\n{res.stderr}")
                logged = docker_log.read_text() if docker_log.exists() else ""
                self.assertNotIn("run --rm", logged, f"container must NEVER launch on {label}")

            # 1a. IPv4 untagged `-j CUSTOM_ALLOW` before tagged DROP where CUSTOM_ALLOW has `-j ACCEPT` -> rejected
            _assert_rejected(
                _run_case(
                    {
                        "DOCKER-USER": [
                            "-A DOCKER-USER -j CUSTOM_ALLOW",
                            good_accept,
                            good_drop,
                            "-A DOCKER-USER -j RETURN",
                        ],
                        "CUSTOM_ALLOW": [
                            "-A CUSTOM_ALLOW -p tcp --dport 53 -j ACCEPT",
                        ],
                    }
                ),
                "IPv4 custom chain containing ACCEPT",
            )

            # 1b. IPv4 untagged `-j UNLISTABLE_CHAIN` where `iptables -S UNLISTABLE_CHAIN` fails -> rejected
            _assert_rejected(
                _run_case(
                    {
                        "DOCKER-USER": [
                            "-A DOCKER-USER -s 172.29.0.0/24 -j UNLISTABLE_CHAIN",
                            good_accept,
                            good_drop,
                            "-A DOCKER-USER -j RETURN",
                        ],
                    }
                ),
                "IPv4 custom chain that cannot be listed",
            )

            # 1c. IPv4 nested custom chains `OUTER -> INNER` where INNER accepts -> rejected
            _assert_rejected(
                _run_case(
                    {
                        "DOCKER-USER": [
                            "-A DOCKER-USER -j OUTER",
                            good_accept,
                            good_drop,
                            "-A DOCKER-USER -j RETURN",
                        ],
                        "OUTER": ["-A OUTER -j LOG", "-A OUTER -j INNER"],
                        "INNER": ["-A INNER -d 1.1.1.1/32 -j ACCEPT"],
                    }
                ),
                "IPv4 nested custom chain containing ACCEPT",
            )

            # 2a. IPv6 untagged `-j CUSTOM6_ALLOW` before tagged DROP where CUSTOM6_ALLOW has `-j ACCEPT` -> rejected
            _assert_rejected(
                _run_case(
                    {"DOCKER-USER": [good_accept, good_drop, "-A DOCKER-USER -j RETURN"]},
                    ipv6_enabled=True,
                    v6_chains={
                        "DOCKER-USER": [
                            "-A DOCKER-USER -j CUSTOM6_ALLOW",
                            good_v6_drop,
                            "-A DOCKER-USER -j RETURN",
                        ],
                        "CUSTOM6_ALLOW": ["-A CUSTOM6_ALLOW -j ACCEPT"],
                    },
                ),
                "IPv6 custom chain containing ACCEPT",
            )

            # 2b. IPv6 untagged `-j CUSTOM6_GOTO` where sub-chain uses `-g` + `RETURN` -> rejected
            _assert_rejected(
                _run_case(
                    {"DOCKER-USER": [good_accept, good_drop, "-A DOCKER-USER -j RETURN"]},
                    ipv6_enabled=True,
                    v6_chains={
                        "DOCKER-USER": [
                            "-A DOCKER-USER -j CUSTOM6_GOTO",
                            good_v6_drop,
                            "-A DOCKER-USER -j RETURN",
                        ],
                        "CUSTOM6_GOTO": ["-A CUSTOM6_GOTO -g CUSTOM6_RET"],
                        "CUSTOM6_RET": ["-A CUSTOM6_RET -j RETURN"],
                    },
                ),
                "IPv6 custom chain with -g + RETURN",
            )

            # 2c. IPv6 cycle `CHAIN_A -> CHAIN_B -> CHAIN_A` -> rejected without infinite recursion
            _assert_rejected(
                _run_case(
                    {"DOCKER-USER": [good_accept, good_drop, "-A DOCKER-USER -j RETURN"]},
                    ipv6_enabled=True,
                    v6_chains={
                        "DOCKER-USER": [
                            "-A DOCKER-USER -j CHAIN_A",
                            good_v6_drop,
                            "-A DOCKER-USER -j RETURN",
                        ],
                        "CHAIN_A": ["-A CHAIN_A -j CHAIN_B"],
                        "CHAIN_B": ["-A CHAIN_B -j CHAIN_A"],
                    },
                ),
                "IPv6 custom chain cycle CHAIN_A -> CHAIN_B -> CHAIN_A",
            )

            # 3. Untagged `-j CUSTOM_ALLOW` scoped to a DISJOINT `-s 10.99.0.0/16` subnet -> allowed
            res_disjoint_jump = _run_case(
                {
                    "DOCKER-USER": [
                        "-A DOCKER-USER -s 10.99.0.0/16 -j CUSTOM_ALLOW",
                        good_accept,
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                    "CUSTOM_ALLOW": ["-A CUSTOM_ALLOW -j ACCEPT"],
                },
                ipv6_enabled=True,
                v6_chains={
                    "DOCKER-USER": [
                        "-A DOCKER-USER -s 2001:db8::/32 -j CUSTOM6_ALLOW",
                        good_v6_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                    "CUSTOM6_ALLOW": ["-A CUSTOM6_ALLOW -j ACCEPT"],
                },
            )
            self.assertEqual(res_disjoint_jump.returncode, 0, res_disjoint_jump.stderr)
            self.assertIn("run --rm", docker_log.read_text())

            # 4. Observational `-j LOG` and custom chain containing only `-j LOG` / `-j DROP` / disjoint ACCEPT -> allowed
            res_obs_ok = _run_case(
                {
                    "DOCKER-USER": [
                        "-A DOCKER-USER -j LOG",
                        "-A DOCKER-USER -j OBS_ONLY",
                        good_accept,
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                    "OBS_ONLY": [
                        "-A OBS_ONLY -j LOG",
                        "-A OBS_ONLY -s 10.99.0.0/16 -j ACCEPT",
                        "-A OBS_ONLY -p udp --dport 1900 -j DROP",
                        "-A OBS_ONLY -j RETURN",
                    ],
                },
                ipv6_enabled=True,
                v6_chains={
                    "DOCKER-USER": [
                        "-A DOCKER-USER -j LOG",
                        "-A DOCKER-USER -j OBS6_ONLY",
                        good_v6_drop,
                        "-A DOCKER-USER -j RETURN",
                    ],
                    "OBS6_ONLY": [
                        "-A OBS6_ONLY -j NFLOG",
                        "-A OBS6_ONLY -j DROP",
                    ],
                },
            )
            self.assertEqual(res_obs_ok.returncode, 0, res_obs_ok.stderr)
            self.assertIn("run --rm", docker_log.read_text())

    def test_privacy_iteration_defaults_windows_prereqs_build_rs_and_cargo_excludes(self):
        privacy_text = (REPO_ROOT / "PRIVACY.md").read_text()
        readme_text = (REPO_ROOT / "README.md").read_text()
        cfg_doc_text = (REPO_ROOT / "docs/configuration.md").read_text()
        getting_started_text = (REPO_ROOT / "docs/getting-started.md").read_text()
        build_rs_text = (REPO_ROOT / "build.rs").read_text()
        cargo_toml_text = (REPO_ROOT / "Cargo.toml").read_text()

        # PRIVACY.md matches Config::default() (`https://llm.selfware.design/v1`) & offline loopback guarantees
        self.assertNotIn("Defaults to local loopback", privacy_text)
        self.assertIn("https://llm.selfware.design/v1", privacy_text)
        self.assertIn("--offline", privacy_text)
        self.assertIn("400", privacy_text)
        self.assertIn("selfware models download", privacy_text)
        self.assertNotIn("selfware models pull", privacy_text)

        # Docs parity for SELFWARE_ENDPOINT default, `--model <MODEL>`, `selfware config set-key`, and Zed settings keys
        self.assertIn(
            "| `SELFWARE_ENDPOINT` | LLM API endpoint | `https://llm.selfware.design/v1` (or configured endpoint) |",
            readme_text,
        )
        self.assertIn("--model <MODEL>", cfg_doc_text)
        self.assertIn("selfware config set-key", cfg_doc_text)
        self.assertNotIn("does not expose a dedicated CLI command for writing to the keyring", cfg_doc_text)

        zed_settings = json.loads((REPO_ROOT / "zed-extension/settings.json").read_text())
        self.assertIn("lsp", zed_settings)
        self.assertIn("selfware", zed_settings["lsp"])
        self.assertIn("context_servers", zed_settings)
        self.assertNotIn("selfware", zed_settings)
        zed_doc_text = (REPO_ROOT / "docs/zed-extension.md").read_text()
        self.assertIn("lsp.selfware.settings", zed_doc_text)
        self.assertIn("context_servers.selfware.settings", zed_doc_text)
        self.assertNotIn("Make sure the `selfware` section is at the top level", zed_doc_text)

        # 400-iteration default in docs
        self.assertNotIn("max_iterations = 100", cfg_doc_text)
        self.assertNotIn("max_iterations = 100", readme_text)
        self.assertIn("max_iterations = 400", cfg_doc_text)
        self.assertIn("max_iterations = 400", readme_text)

        # Windows installer prerequisites documented in README.md and docs/getting-started.md
        for doc_name, doc_text in (("README.md", readme_text), ("docs/getting-started.md", getting_started_text)):
            for token in ("PowerShell 5.1+", "Get-FileHash", "Expand-Archive", "cosign.exe", "-AllowUnverifiedCosign"):
                self.assertIn(token, doc_text, f"{doc_name} missing Windows installer prerequisite {token!r}")

        # build.rs tracks worktree source edits via `git ls-files -z` with non-git fallbacks
        self.assertIn('"ls-files"', build_rs_text)
        self.assertIn('"-z"', build_rs_text)
        self.assertIn("emit_non_git_rerun_fallbacks", build_rs_text)

        # Cargo.toml excludes non-crate directories for crates.io 10 MiB tarball headroom
        for excluded in (
            '"/scripts/benchmarks/"',
            '"/scripts/knowledge_base/"',
            '"/scripts/licenses/"',
            '"/fuzz/"',
            '"/bench_results/"',
            '"/vscode-selfware/"',
            '"/editors/"',
            '"/k8s/"',
            '"/deploy/"',
            '"/formal/*.json"',
            '"/src/phi/policy_tests.rs"',
        ):
            self.assertIn(excluded, cargo_toml_text, f"Cargo.toml missing exclude {excluded}")

    def test_audit06_contained_and_sealed_sandbox_hardening(self):
        # 1. NET_NAME leading '-' (e.g. `--help` or `-evil`) is rejected immediately.
        for bad_net in ("--help", "-n", "-contained", ".bad", ":bad"):
            env = os.environ.copy()
            env["NET_NAME"] = bad_net
            res = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "unlock"],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res.returncode, 0, f"expected NET_NAME={bad_net!r} to be rejected")
            self.assertIn("invalid NET_NAME", res.stderr)

        # 2. Single-line compact JSON multi-subnet extraction, duplicate --comment rejection,
        #    sibling `contained-egress-2` isolation, and IPv4+IPv6 tokenized `unlock` preserving quoted spaces.
        with tempfile.TemporaryDirectory(prefix="audit06_contained_") as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            v4_file = root / "v4.rules"
            v6_file = root / "v6.rules"
            deleted_log = root / "deleted.log"

            _write_exec(
                bin_dir / "sudo",
                "#!/bin/bash\n"
                'if [ "${1:-}" = "-S" ]; then shift; fi\n'
                'if [ "${1:-}" = "-p" ]; then shift 2; fi\n'
                'cmd="${1:-}"\n'
                'case "$cmd" in\n'
                '  iptables-save) cat "$STATE_DIR/v4.rules"; exit 0 ;;\n'
                '  ip6tables-save) cat "$STATE_DIR/v6.rules"; exit 0 ;;\n'
                '  iptables)\n'
                '    if [ "${2:-}" = "-S" ]; then cat "$STATE_DIR/v4.rules"; exit 0; fi\n'
                '    if [ "${2:-}" = "-D" ]; then\n'
                '      shift 2\n'
                '      printf "v4:%s\\n" "$*" >> "$STATE_DIR/deleted.log"\n'
                '      grep -Fv -- \'--comment "selfware-contained:contained-egress"\' "$STATE_DIR/v4.rules" > "$STATE_DIR/v4.tmp" || true\n'
                '      mv "$STATE_DIR/v4.tmp" "$STATE_DIR/v4.rules"\n'
                '      exit 0\n'
                '    fi\n'
                '    ;;\n'
                '  ip6tables)\n'
                '    if [ "${2:-}" = "-S" ]; then cat "$STATE_DIR/v6.rules"; exit 0; fi\n'
                '    if [ "${2:-}" = "-D" ]; then\n'
                '      shift 2\n'
                '      printf "v6:%s\\n" "$*" >> "$STATE_DIR/deleted.log"\n'
                '      grep -Fv -- \'--comment "selfware-contained:contained-egress"\' "$STATE_DIR/v6.rules" > "$STATE_DIR/v6.tmp" || true\n'
                '      mv "$STATE_DIR/v6.tmp" "$STATE_DIR/v6.rules"\n'
                '      exit 0\n'
                '    fi\n'
                '    ;;\n'
                'esac\n'
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "docker",
                "#!/bin/bash\n"
                'if [ "${1:-}" = "network" ] && [ "${2:-}" = "inspect" ]; then\n'
                '  if [ "${3:-}" = "--format" ]; then\n'
                '    exit 0\n'
                "  fi\n"
                '  printf "%s\\n" "${MOCK_COMPACT_JSON:-}"\n'
                "  exit 0\n"
                "fi\n"
                "exit 0\n",
            )
            _write_exec(bin_dir / "dig", "#!/bin/bash\necho '203.0.113.10'\n")

            tag = "selfware-contained:contained-egress"
            sibling_tag = "selfware-contained:contained-egress-2"
            good_accept = (
                f'-A DOCKER-USER -s 172.29.0.0/24 -d 203.0.113.10/32 -p tcp -m tcp --dport 8443 '
                f'-m comment --comment "{tag}" -j ACCEPT'
            )
            good_drop = f'-A DOCKER-USER -s 172.29.0.0/24 -m comment --comment "{tag}" -j DROP'

            base_env = os.environ.copy()
            base_env["PATH"] = f"{bin_dir}:{base_env.get('PATH', '')}"
            base_env["STATE_DIR"] = str(root)
            base_env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
            base_env["SELFWARE_ENDPOINT"] = "https://llm.example.com:8443/v1"

            # 2a. Single-line compact JSON with 2 IPv4 subnets MUST extract both and fail closed!
            v4_file.write_text("\n".join(["-N DOCKER-USER", good_accept, good_drop, "-A DOCKER-USER -j RETURN"]) + "\n")
            v6_file.write_text("-N DOCKER-USER\n-A DOCKER-USER -j RETURN\n")
            env_multi = dict(
                base_env,
                MOCK_COMPACT_JSON='[{"EnableIPv6":false,"IPAM":{"Config":[{"Subnet":"172.29.0.0/24"},{"Subnet":"172.30.0.0/24"}]}}]',
            )
            res_multi = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo nope"],
                env=env_multi,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_multi.returncode, 0)
            self.assertIn("multiple IPv4 subnets", res_multi.stderr)

            # 2b. Single-line compact JSON with IPv4 + IPv6 subnet MUST extract IPv6 subnet and enforce ip6tables DROP!
            env_v6_compact = dict(
                base_env,
                MOCK_COMPACT_JSON='[{"EnableIPv6":true,"IPAM":{"Config":[{"Subnet":"172.29.0.0/24"},{"Subnet":"fd00:dead:beef::/64"}]}}]',
            )
            res_v6_missing = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo nope"],
                env=env_v6_compact,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_v6_missing.returncode, 0)
            self.assertIn("ip6tables", res_v6_missing.stderr)

            # 2c. Sibling `contained-egress-2` and quoted operator note mentioning `$COMMENT_TAG` on disjoint subnets
            #     are allowed by `verify_lockdown_active`, while duplicate `--comment` on `$COMMENT_TAG` fails closed.
            env_single = dict(
                base_env,
                MOCK_COMPACT_JSON='[{"EnableIPv6":false,"IPAM":{"Config":[{"Subnet":"172.29.0.0/24"}]}}]',
            )
            v4_file.write_text(
                "\n".join(
                    [
                        "-N DOCKER-USER",
                        f'-A DOCKER-USER -s 172.30.0.0/24 -m comment --comment "{sibling_tag}" -j ACCEPT',
                        f'-A DOCKER-USER -s 10.88.0.0/16 -m comment --comment "operator note mentioning {tag}" -j ACCEPT',
                        good_accept,
                        good_drop,
                        "-A DOCKER-USER -j RETURN",
                    ]
                )
                + "\n"
            )
            res_sibling_ok = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo ok"],
                env=env_single,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res_sibling_ok.returncode, 0, res_sibling_ok.stderr)

            # Duplicate --comment on a rule matching `$COMMENT_TAG` MUST fail closed in both verify and unlock.
            v4_file.write_text(
                "\n".join(
                    [
                        "-N DOCKER-USER",
                        good_accept,
                        f'-A DOCKER-USER -s 172.29.0.0/24 -m comment --comment "{tag}" -m comment --comment "other" -j DROP',
                        "-A DOCKER-USER -j RETURN",
                    ]
                )
                + "\n"
            )
            res_dup_verify = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "run", "echo nope"],
                env=env_single,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_dup_verify.returncode, 0)
            res_dup_unlock = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "unlock"],
                env=env_single,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_dup_unlock.returncode, 0)

            # 2d. Clean IPv4 + IPv6 unlock deletes ONLY exact `$COMMENT_TAG` rules and preserves sibling `contained-egress-2`
            #     and multi-word quoted operator comments untouched.
            if deleted_log.exists():
                deleted_log.unlink()
            v4_file.write_text(
                "\n".join(
                    [
                        "*filter",
                        ":DOCKER-USER - [0:0]",
                        f'-A DOCKER-USER -s 172.30.0.0/24 -m comment --comment "{sibling_tag}" -j DROP',
                        f'-A DOCKER-USER -s 10.88.0.0/16 -m comment --comment "keep spaces and {tag} text" -j ACCEPT',
                        good_accept,
                        good_drop,
                        "COMMIT",
                    ]
                )
                + "\n"
            )
            v6_file.write_text(
                "\n".join(
                    [
                        "*filter",
                        ":DOCKER-USER - [0:0]",
                        f'-A DOCKER-USER -s fd00:2::/64 -m comment --comment "{sibling_tag}" -j DROP',
                        f'-A DOCKER-USER -s fd00:dead:beef::/64 -m comment --comment "{tag}" -j DROP',
                        "COMMIT",
                    ]
                )
                + "\n"
            )
            res_unlock = subprocess.run(
                ["bash", str(REPO_ROOT / "deploy/contained/run-contained.sh"), "unlock"],
                env=env_v6_compact,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res_unlock.returncode, 0, res_unlock.stderr)
            self.assertIn("egress lockdown removed", res_unlock.stdout)
            del_text = deleted_log.read_text()
            self.assertNotIn(sibling_tag, del_text)
            self.assertNotIn("keep spaces", del_text)
            self.assertIn("v4:DOCKER-USER", del_text)
            self.assertIn("v6:DOCKER-USER", del_text)

        # 3. `scripts/sealed_dev_sandbox.sh` rejects globs (`*`), `.`, `..`, and leading `-` in `--allow`
        #    even when `$PWD` contains files whose names look like valid domains!
        with tempfile.TemporaryDirectory(prefix="audit06_sds_") as tmp_sds:
            ws = Path(tmp_sds) / "project"
            ws.mkdir()
            (ws / "evil.example.com").write_text("glob bait\n")
            for bad_allow in ("*", "*.com", ".", "..", "foo..bar.com", "-flag.example.com", "example-.com", ""):
                res_sds = subprocess.run(
                    [
                        "bash",
                        str(REPO_ROOT / "scripts/sealed_dev_sandbox.sh"),
                        "--egress",
                        "none",
                        "--workspace",
                        str(ws),
                        "--allow",
                        bad_allow,
                        "--",
                        "echo",
                        "nope",
                    ],
                    cwd=ws,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(res_sds.returncode, 0, f"expected --allow {bad_allow!r} to fail closed")
                self.assertIn("invalid domain in --allow", res_sds.stderr)

    def test_shard_r7_ci_release_mobile_precommit_docker_zed_and_editor_contracts(self):
        import importlib.util
        import sys
        import types

        ci_text = (REPO_ROOT / ".github/workflows/ci.yml").read_text()
        sec_text = (REPO_ROOT / ".github/workflows/security.yml").read_text()
        rel_text = (REPO_ROOT / ".github/workflows/release.yml").read_text()
        mob_text = (REPO_ROOT / ".github/workflows/mobile-ci.yml").read_text()
        parity_text = (REPO_ROOT / "scripts/check_ci_parity.sh").read_text()
        rule1_gate_text = (REPO_ROOT / "scripts/check_rule1_gate.sh").read_text()
        hooks_text = (REPO_ROOT / "scripts/install-hooks.sh").read_text()
        precommit_yaml = (REPO_ROOT / ".pre-commit-config.yaml").read_text()
        dockerignore_text = (REPO_ROOT / ".dockerignore").read_text()
        contained_df = (REPO_ROOT / "deploy/contained/Dockerfile").read_text()
        contained_sh = (REPO_ROOT / "deploy/contained/run-contained.sh").read_text()
        zed_toml = (REPO_ROOT / "zed-extension/extension.toml").read_text()
        zed_rs = (REPO_ROOT / "zed-extension/src/lib.rs").read_text()
        zed_doc = (REPO_ROOT / "docs/zed-extension.md").read_text()
        nvim_lua = (REPO_ROOT / "editors/neovim/selfware-codemap.lua").read_text()

        # 1. MD #20 / BC-7 & MD #21 & P2-18: selfware-web, selfware-mobile, vscode-selfware, and v* tag CI parity
        self.assertIn("tags: ['v*']", ci_text)
        for required_web_cmd in (
            "cargo fmt -p selfware-web -- --check",
            "cargo clippy -p selfware-web --all-targets -- -D warnings",
            "cargo test -p selfware-web",
        ):
            self.assertIn(required_web_cmd, ci_text)
            self.assertIn(required_web_cmd, parity_text)
        self.assertIn("cargo test -p selfware-mobile --tests", parity_text)
        self.assertIn("vscode-selfware", parity_text)
        self.assertIn("npm test", parity_text)
        self.assertIn("vscode-extension:", ci_text)
        self.assertIn("working-directory: vscode-selfware", ci_text)
        self.assertIn("node-version: '20'", ci_text)
        self.assertIn("npm test", ci_text)

        # 2. MD #25 / BC-5 / BC-2 / MD #26 / P2-18: 40-char action SHA pins across release.yml, ci.yml, and security.yml
        top_before_jobs = rel_text.split("\njobs:\n", 1)[0]
        self.assertIn("permissions:\n  contents: read", top_before_jobs)
        self.assertNotIn("id-token: write", top_before_jobs)
        self.assertEqual(rel_text.count("id-token: write"), 1)
        sign_block = rel_text.split("\n  sign-release:\n", 1)[1]
        self.assertIn("id-token: write", sign_block)

        live_ep_text = (REPO_ROOT / ".github/workflows/live-endpoint.yml").read_text()
        sha_pin_re = r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*@[0-9a-f]{40}$"
        for wf_label, wf_body, min_uses in (
            ("release.yml", rel_text, 15),
            ("ci.yml", ci_text, 40),
            ("security.yml", sec_text, 5),
            ("mobile-ci.yml", mob_text, 18),
            ("live-endpoint.yml", live_ep_text, 8),
        ):
            wf_uses = re.findall(r"^\s*(?:-\s*)?uses:\s*(\S+)", wf_body, re.M)
            self.assertGreaterEqual(len(wf_uses), min_uses, wf_label)
            for action_ref in wf_uses:
                self.assertRegex(
                    action_ref,
                    sha_pin_re,
                    f"unpinned action in {wf_label}: {action_ref}",
                )

        self.assertIn("cargo build --release --locked", rel_text)
        self.assertIn("cargo metadata --locked", rel_text)
        self.assertIn("cargo fetch --locked", rel_text)
        self.assertIn("verify-ci-status:", rel_text)
        self.assertIn("--paginate", rel_text)
        self.assertIn("cargo test --locked --test redteam_gate_test", rel_text)
        self.assertIn("needs: [build, sbom, verify-ci-status, resolve]", rel_text)
        self.assertIn("needs: [release, verify-ci-status, resolve]", rel_text)
        self.assertIn("needs: [verify-release, sign-release, release, verify-ci-status, resolve]", rel_text)
        self.assertGreaterEqual(rel_text.count("draft: true"), 2)
        self.assertIn('gh release edit "$RELEASE_TAG" --repo "${GITHUB_REPOSITORY}" --draft=false', rel_text)
        self.assertIn("cp scripts/install.sh artifacts/installers/install.sh", rel_text)
        self.assertIn("cp scripts/install.ps1 artifacts/installers/install.ps1", rel_text)
        self.assertIn("git merge-base --is-ancestor", rel_text)

        self.assertNotIn('"$bench_rc" -ge 126', rel_text)
        self.assertNotIn('"$bench_rc" -ne 1', rel_text)
        self.assertNotIn("($benchExit -ne 0) -and ($benchExit -ne 1)", rel_text)
        self.assertNotIn('r.get("zero_egress_verified", True)', rel_text)
        self.assertNotIn("$null -eq $benchReport.PSObject.Properties['zero_egress_verified']", rel_text)
        self.assertEqual(rel_text.count('assert "zero_egress_verified" in r and r["zero_egress_verified"] is True'), 2)
        self.assertEqual(rel_text.count('assert r.get("all_run_axes_passed") is True'), 2)
        self.assertIn("if ($benchExit -ne 0)", rel_text)
        self.assertIn("($benchExit -eq 0) -and ($benchReport.all_run_axes_passed -eq $true)", rel_text)
        self.assertIn("$hasZeroEgressProp -and ($benchReport.zero_egress_verified -is [bool])", rel_text)

        # 3. BC-1 & P2-18: mobile-ci.yml binds EXPECTED_SHA: ${{ github.sha }} and verifies 40-char receipt["git_sha"]
        self.assertNotIn('"git_sha": "${GITHUB_SHA:-unknown}"', mob_text)
        self.assertNotIn('assert git_sha != "${GITHUB_SHA:-unknown}"', mob_text)
        self.assertEqual(mob_text.count("EXPECTED_SHA: ${{ github.sha }}"), 3)
        self.assertEqual(
            mob_text.count('assert receipt["git_sha"] == os.environ["EXPECTED_SHA"] and len(receipt["git_sha"]) == 40'),
            3,
        )

        # 4. MD #27 & P2-18: check_ci_parity.sh matches ci.yml bash -n list (including check_rule1_gate.sh)
        ci_bash_n = set(re.findall(r"bash -n\s+(\S+)", ci_text))
        parity_bash_n = set(re.findall(r"bash -n\s+(\S+)", parity_text))
        self.assertTrue(ci_bash_n, "expected bash -n checks in ci.yml")
        self.assertIn("scripts/check_rule1_gate.sh", parity_bash_n)
        self.assertEqual(ci_bash_n, parity_bash_n)
        self.assertIn("cargo test --test redteam_gate_test", parity_text)
        self.assertNotIn("cargo test --no-default-features --test redteam_gate_test", parity_text)

        # 5. BC-6, BC-12 & P2-18: unified Rule 1 gate across install-hooks.sh, .pre-commit-config.yaml, and check_rule1_gate.sh
        self.assertIn("install-hooks.sh", rule1_gate_text)
        self.assertIn("--run", rule1_gate_text)
        self.assertNotIn("cargo fmt -- --check", rule1_gate_text)
        self.assertNotIn("cargo clippy --all-targets -- -D warnings", rule1_gate_text)
        for step in ("disk-guard-check", "fmt", "clippy", "doc", "test", "check", "disk-guard-sweep"):
            self.assertIn(f"sh scripts/install-hooks.sh --step {step}", precommit_yaml)
        self.assertNotIn("types: [rust]", precommit_yaml)
        self.assertGreaterEqual(precommit_yaml.count("always_run: true"), 7)
        self.assertIn("rev: c4a0b883114b00d8d76b479c820ce7950211c99b", precommit_yaml)
        for cmd in (
            "scripts/disk_guard.sh check",
            "scripts/disk_guard.sh sweep --drop-test-bins",
            "cargo fmt --all -- --check",
            "cargo fmt --manifest-path zed-extension/Cargo.toml -- --check",
            "cargo clippy -p selfware-mobile --all-targets -- -D warnings",
            "cargo clippy -p selfware-web --all-targets -- -D warnings",
            "cargo clippy --manifest-path zed-extension/Cargo.toml --all-targets -- -D warnings",
        ):
            self.assertIn(cmd, hooks_text)

        # 6. BC-9, BC-10 & P2-17: .dockerignore exclusions + mandatory SELFWARE_BIN_SHA256 in Dockerfile & run-contained.sh
        dockerignore_lines = {ln.strip() for ln in dockerignore_text.splitlines() if ln.strip() and not ln.startswith("#")}
        for excluded in (
            "selfware.toml",
            ".env",
            ".env.*",
            "*.env",
            "*.pem",
            "*.key",
            ".ssh/",
            ".aws/",
            ".cargo/credentials*",
            ".selfware/",
            "models/",
            "bench_results/",
            "docs/reviews/",
        ):
            self.assertIn(excluded, dockerignore_lines)
        self.assertNotIn("debian:bullseye-slim", contained_df)
        self.assertIn("FROM docker.io/library/debian:bookworm-slim", contained_df)
        self.assertIn("ARG SELFWARE_BIN_SHA256", contained_df)
        self.assertIn('if [ -z "${SELFWARE_BIN_SHA256}" ]', contained_df)
        self.assertIn("sha256sum -c -", contained_df)
        self.assertIn('--build-arg "SELFWARE_BIN_SHA256=${BIN_SHA256}"', contained_sh)
        self.assertNotIn('ENV_ARGS+=(-e "SELFWARE_API_KEY=$SELFWARE_API_KEY")', contained_sh)
        self.assertIn("ENV_ARGS+=(-e SELFWARE_API_KEY)", contained_sh)
        for cred_pat in (".kube", ".git", ".docker", ".cargo/credentials"):
            self.assertIn(cred_pat, contained_sh)
        self.assertIn("SW_ALLOW_INCOMPLETE_PARITY", parity_text)
        self.assertIn("INCOMPLETE (SKIPPED:", parity_text)

        # 7. MD #28, MD #32 & P2-15: Zed capability narrowing (zero shells/PowerShell/globstars)
        self.assertNotIn('command = "*", args = ["**"]', zed_toml)
        zed_toml_lower = zed_toml.lower()
        for forbidden_substr in (
            "powershell",
            "pwsh",
            "bash",
            "cmd.exe",
            "-command",
            "-encodedcommand",
        ):
            self.assertNotIn(forbidden_substr, zed_toml_lower, f"forbidden token {forbidden_substr!r} in extension.toml")
        self.assertIsNone(
            re.search(r'(?:^|[/\\"\s])(?:powershell|pwsh|sh|bash|cmd)(?:\.exe)?(?:$|["\s])', zed_toml, re.I | re.M),
            "shell interpreter token must never appear in extension.toml",
        )
        zed_prod_rs = zed_rs.split("#[cfg(test)]", 1)[0].lower()
        self.assertNotIn("powershell", zed_prod_rs)
        self.assertNotIn("pwsh", zed_prod_rs)

        cap_entries = re.findall(
            r'\{\s*kind\s*=\s*"process:exec"\s*,\s*command\s*=\s*"((?:\\.|[^"\\])*)"\s*,\s*args\s*=\s*\[([^\]]*)\]\s*\}',
            zed_toml,
        )
        self.assertGreaterEqual(len(cap_entries), 14)
        forbidden_interp_stems = {"powershell", "pwsh", "sh", "bash", "cmd", "zsh", "python", "python3", "node", "env"}
        forbidden_shell_flags = {"-command", "-encodedcommand", "-enc", "-c", "/c", "-e"}
        parsed_caps = []
        for raw_cmd, raw_args in cap_entries:
            cmd = raw_cmd.replace("\\\\", "\\")
            args = re.findall(r'"([^"]*)"', raw_args)
            self.assertNotIn("**", args, f"globstar '**' is forbidden in Zed capability args: {(cmd, args)}")
            cmd_leaf = cmd.replace("\\", "/").rsplit("/", 1)[-1].lower()
            cmd_stem = cmd_leaf[:-4] if cmd_leaf.endswith(".exe") else cmd_leaf
            self.assertNotIn(cmd_stem, forbidden_interp_stems, f"forbidden interpreter in extension.toml: {cmd}")
            for a in args:
                self.assertNotIn(a.lower(), forbidden_shell_flags, f"forbidden shell flag in extension.toml: {(cmd, args)}")
            if cmd in ("/usr/bin/which", "/bin/which", "which", r"C:\Windows\System32\where.exe", "where.exe"):
                self.assertIn(args, (["selfware"], ["selfware.exe"]))
            parsed_caps.append((cmd, args))

        def zed_allows(desired_cmd: str, desired_args: list[str]) -> bool:
            for cap_cmd, cap_args in parsed_caps:
                if cap_cmd != desired_cmd and cap_cmd != "*":
                    continue
                matched = True
                used_globstar = False
                for ix, pat in enumerate(cap_args):
                    if pat == "**":
                        used_globstar = True
                        break
                    if ix >= len(desired_args) or (pat != "*" and pat != desired_args[ix]):
                        matched = False
                        break
                if matched and (used_globstar or len(cap_args) == len(desired_args)):
                    return True
            return False

        self.assertTrue(zed_allows("/opt/custom/selfware", ["--version"]))
        self.assertTrue(zed_allows("/usr/local/bin/selfware", ["lsp"]))
        self.assertTrue(zed_allows("/usr/local/bin/selfware", ["lsp", "--offline"]))
        self.assertTrue(zed_allows("/usr/local/bin/selfware", ["mcp-server"]))
        self.assertTrue(zed_allows("/usr/local/bin/selfware", ["mcp-server", "--offline"]))
        self.assertTrue(
            zed_allows(
                "/usr/local/bin/selfware",
                ["--quiet", "--no-color", "--ascii", "graph", "/work/repo", "--format", "mermaid", "--max-nodes", "40"],
            )
        )
        self.assertTrue(
            zed_allows(
                "/usr/local/bin/selfware",
                [
                    "--quiet",
                    "--no-color",
                    "--ascii",
                    "graph",
                    "/work/repo",
                    "--format",
                    "mermaid",
                    "--max-nodes",
                    "40",
                    "--focus",
                    "knowledge_graph",
                ],
            )
        )
        self.assertTrue(zed_allows("/usr/bin/which", ["selfware"]))
        self.assertTrue(zed_allows("where.exe", ["selfware.exe"]))
        self.assertTrue(zed_allows(r"C:\Windows\System32\where.exe", ["selfware"]))
        self.assertTrue(zed_allows("/usr/bin/realpath", ["--", "/usr/local/bin/selfware"]))
        self.assertTrue(zed_allows("/usr/bin/test", ["-f", "/usr/local/bin/selfware"]))

        self.assertFalse(
            zed_allows(
                "powershell.exe",
                ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "Get-Item"],
            )
        )
        self.assertFalse(zed_allows("pwsh", ["-Command", "Get-Item"]))
        self.assertFalse(zed_allows("cmd.exe", ["/C", "whoami"]))
        self.assertFalse(zed_allows("/bin/sh", ["-c", "id"]))
        self.assertFalse(zed_allows("/bin/bash", ["-c", "id"]))
        self.assertFalse(zed_allows("/usr/bin/which", ["sh"]))
        self.assertFalse(zed_allows("where.exe", ["cmd.exe"]))
        self.assertFalse(
            zed_allows(
                "/usr/local/bin/selfware",
                ["--quiet", "--no-color", "--ascii", "graph", "/work/repo", "--yolo"],
            )
        )
        self.assertFalse(zed_allows("/usr/local/bin/selfware", ["run", "-m", "yolo", "pwn"]))
        self.assertFalse(zed_allows("powershell.exe", ["-EncodedCommand", "AAAA"]))
        self.assertFalse(zed_allows("/usr/bin/curl", ["https://evil.invalid"]))

        self.assertNotIn("including endpoint, model, and capabilities", zed_doc)
        self.assertIn("`endpoint` and `model`", zed_doc)

        self.assertIn('root .. "/codegraph.json"', nvim_lua)
        self.assertIn('root .. "/.selfware/codegraph.json"', nvim_lua)
        self.assertIn('root .. "/.selfware"', nvim_lua)

        # Dynamically verify Sublime plugin graph path precedence & symlink refusal
        status_messages: list[str] = []
        mock_sublime = types.ModuleType("sublime")
        mock_sublime.status_message = lambda msg: status_messages.append(msg)
        mock_sublime_plugin = types.ModuleType("sublime_plugin")
        mock_sublime_plugin.WindowCommand = object
        mock_sublime_plugin.TextCommand = object

        saved_sub = sys.modules.get("sublime")
        saved_plug = sys.modules.get("sublime_plugin")
        sys.modules["sublime"] = mock_sublime
        sys.modules["sublime_plugin"] = mock_sublime_plugin
        try:
            spec = importlib.util.spec_from_file_location(
                "selfware_codemap_sublime_test",
                REPO_ROOT / "editors/sublime/selfware_codemap.py",
            )
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)

            class _Win:
                def __init__(self, folder: Path):
                    self._folder = str(folder)

                def folders(self):
                    return [self._folder]

            with tempfile.TemporaryDirectory(prefix="r7_sublime_") as td:
                ws = Path(td) / "ws"
                ws.mkdir()
                (ws / ".selfware").mkdir()
                (ws / ".selfware" / "codegraph.json").write_text(
                    json.dumps({"nodes": [{"id": "from_dot_selfware", "kind": "mod", "tokens": 10}], "edges": []})
                )
                # Falls back to <root>/.selfware/codegraph.json when <root>/codegraph.json is absent
                nodes_dot = mod._load_graph(_Win(ws))
                self.assertEqual([n["id"] for n in nodes_dot], ["from_dot_selfware"])

                # Prefers <root>/codegraph.json when both exist
                (ws / "codegraph.json").write_text(
                    json.dumps({"nodes": [{"id": "from_root", "kind": "mod", "tokens": 20}], "edges": []})
                )
                nodes_root = mod._load_graph(_Win(ws))
                self.assertEqual([n["id"] for n in nodes_root], ["from_root"])

                # Refuses symlinked .selfware directory when no regular root codegraph.json exists
                (ws / "codegraph.json").unlink()
                shutil.rmtree(ws / ".selfware")
                outside = Path(td) / "outside"
                outside.mkdir()
                (outside / "codegraph.json").write_text(
                    json.dumps({"nodes": [{"id": "escaped", "kind": "mod", "tokens": 1}], "edges": []})
                )
                (ws / ".selfware").symlink_to(outside)
                status_messages.clear()
                nodes_sym = mod._load_graph(_Win(ws))
                self.assertEqual(nodes_sym, [])
                self.assertTrue(any("symlink" in m for m in status_messages), status_messages)
        finally:
            if saved_sub is None:
                sys.modules.pop("sublime", None)
            else:
                sys.modules["sublime"] = saved_sub
            if saved_plug is None:
                sys.modules.pop("sublime_plugin", None)
            else:
                sys.modules["sublime_plugin"] = saved_plug

    def test_shard_m6_fail_closed_release_gate_mandatory_contained_sha_and_docs(self):
        import hashlib
        import sys
        import textwrap

        # 1. Dynamically extract and execute release.yml's verify_ci_status.py fail-closed verifier
        rel_text = (REPO_ROOT / ".github/workflows/release.yml").read_text()
        py_match = re.search(
            r'cat > "\$verifier_py" <<\'PY\'\n(.*?)\n\s+PY\n',
            rel_text,
            re.S,
        )
        self.assertIsNotNone(py_match, "missing verifier_py heredoc in release.yml")
        verifier_src = textwrap.dedent(py_match.group(1))

        with tempfile.TemporaryDirectory(prefix="m6_rel_gate_") as td:
            td_path = Path(td)
            verifier_py = td_path / "verify_ci_status.py"
            verifier_py.write_text(verifier_src, encoding="utf-8")
            checks_f = td_path / "checks.ndjson"
            statuses_f = td_path / "statuses.ndjson"

            def run_gate(
                check_runs: list[dict],
                statuses: list[dict],
                *,
                repo: str = "architehc/selfware",
                run_id: str = "424242",
                allow_wait: bool = False,
                extra_env=None,
            ) -> subprocess.CompletedProcess:
                checks_f.write_text(
                    "\n".join(json.dumps(c) for c in check_runs) + ("\n" if check_runs else ""),
                    encoding="utf-8",
                )
                statuses_f.write_text(
                    "\n".join(json.dumps(s) for s in statuses) + ("\n" if statuses else ""),
                    encoding="utf-8",
                )
                cmd = [sys.executable, str(verifier_py), str(checks_f), str(statuses_f), repo, run_id]
                if allow_wait:
                    cmd.append("--allow-wait")
                env = os.environ.copy()
                env.pop("SUPERSEDED_RELEASE_RUN_IDS", None)
                if extra_env:
                    env.update(extra_env)
                return subprocess.run(cmd, capture_output=True, text=True, check=False, env=env)

            good_test = {
                "name": "Test ubuntu-24.04 / default",
                "status": "completed",
                "conclusion": "success",
                "details_url": "https://github.com/architehc/selfware/actions/runs/111111/job/1",
                "app": {"slug": "github-actions"},
            }
            good_lint = {
                "name": "Lint",
                "status": "completed",
                "conclusion": "success",
                "details_url": "https://github.com/architehc/selfware/actions/runs/111111/job/2",
                "app": {"slug": "github-actions"},
            }
            same_release_job = {
                "name": "Pre-sign CI & locked test gate",
                "status": "in_progress",
                "conclusion": None,
                "details_url": "https://github.com/architehc/selfware/actions/runs/424242/job/99",
                "app": {"slug": "github-actions"},
            }

            # 1a. Zero check-runs -> fails closed (exit 1)
            self.assertEqual(run_gate([], []).returncode, 1)
            # 1b. Only current Release run's own jobs -> other_check_runs == [] -> fails closed (exit 1)
            self.assertEqual(run_gate([same_release_job], []).returncode, 1)
            # 1c. Spoofed details_url with prefix collision `/actions/runs/4242420/job/1` or external host -> NOT skipped, fails closed
            spoofed = dict(
                same_release_job,
                status="completed",
                conclusion="failure",
                details_url="https://github.com/architehc/selfware/actions/runs/4242420/job/1",
            )
            self.assertEqual(run_gate([good_test, good_lint, spoofed], []).returncode, 1)
            # 1d. Incomplete (`in_progress` / `queued`) non-self check-run -> fails closed (exit 1; or exit 2 when --allow-wait)
            in_prog = dict(good_lint, status="in_progress", conclusion=None)
            self.assertEqual(run_gate([good_test, in_prog], []).returncode, 1)
            self.assertEqual(run_gate([good_test, in_prog], [], allow_wait=True).returncode, 2)
            # If one job already failed while another is in_progress, even --allow-wait fails immediately with exit 1!
            failed_job = dict(good_test, conclusion="failure")
            self.assertEqual(run_gate([failed_job, in_prog], [], allow_wait=True).returncode, 1)
            # 1e. `cancelled` check-run -> fails closed (exit 1)
            self.assertEqual(run_gate([good_test, dict(good_lint, conclusion="cancelled")], []).returncode, 1)
            # 1f. Missing required `Test` or `Lint`/`Clippy` check-run -> fails closed (exit 1)
            only_sec = {
                "name": "Container Security Scan",
                "status": "completed",
                "conclusion": "success",
                "details_url": "https://github.com/architehc/selfware/actions/runs/222222/job/1",
            }
            self.assertEqual(run_gate([only_sec], []).returncode, 1)
            self.assertEqual(run_gate([good_test], []).returncode, 1)
            self.assertEqual(run_gate([good_lint], []).returncode, 1)
            # 1g. Commit status `pending`, `failure`, or `error` -> fails closed (exit 1)
            for bad_state in ("pending", "failure", "error"):
                self.assertEqual(
                    run_gate([good_test, good_lint], [{"id": 1, "context": "ext/ci", "state": bad_state}]).returncode,
                    1,
                )
            # 1h. Minimal/partial check-run set (`Test` + `Lint` only) MUST fail closed (exit 1)
            skipped_formal = {
                "id": 90,
                "name": "Formal models (Lean)",
                "status": "completed",
                "conclusion": "skipped",
                "details_url": "https://github.com/architehc/selfware/actions/runs/111111/job/90",
                "app": {"slug": "github-actions"},
            }
            self.assertEqual(
                run_gate(
                    [same_release_job, good_test, good_lint, skipped_formal],
                    [{"id": 2, "context": "ext/ci", "state": "success"}],
                ).returncode,
                1,
            )

            # 1i. Complete 28-job required CI matrix + conditional formal pair + latest-attempt re-run collapsing (A-P2-16)
            required_ci_names = (
                "Test ubuntu-24.04 / default",
                "Test ubuntu-24.04 / extras",
                "Test macos-15 / default",
                "Test macos-15 / extras",
                "Build release ubuntu-24.04",
                "Build release macos-15",
                "Windows smoke (windows-2022)",
                "Windows smoke (windows-11-arm)",
                "Windows PowerShell installer (windows-latest)",
                "Linux ARM64 engine & CLI checks",
                "Red-team corpus gate ubuntu-24.04",
                "Red-team corpus gate macos-15",
                "Lint",
                "Test (no default features)",
                "Web WASM/WebGPU crate (fmt + clippy + unit tests)",
                "Zed extension (unit tests + wasm32-wasip1)",
                "VS Code extension (tsc + webview security unit tests)",
                "Offline E2E, R1-R4 acceptance & editor graph journey",
                "Docker source-build validation",
                "Container 4-OS matrix (docker)",
                "Container 4-OS matrix (podman)",
                "MSRV (1.95.0) / default",
                "MSRV (1.95.0) / extras",
                "Benchmarks",
                "Documentation",
                "Security Audit",
                "Code Coverage",
                "Cargo Deny",
            )
            full_ci_checks = [
                {
                    "id": 100 + idx,
                    "name": job_name,
                    "status": "completed",
                    "conclusion": "success",
                    "details_url": f"https://github.com/architehc/selfware/actions/runs/111111/job/{100 + idx}",
                    "app": {"slug": "github-actions"},
                }
                for idx, job_name in enumerate(required_ci_names, 1)
            ] + [
                {
                    "id": 199,
                    "name": "Formal models changed?",
                    "status": "completed",
                    "conclusion": "success",
                    "details_url": "https://github.com/architehc/selfware/actions/runs/111111/job/199",
                    "app": {"slug": "github-actions"},
                },
                skipped_formal,
            ]

            res_ok = run_gate(
                [same_release_job] + full_ci_checks,
                [{"id": 2, "context": "ext/ci", "state": "success"}],
            )
            self.assertEqual(res_ok.returncode, 0, res_ok.stderr)

            # Required CI job marked `skipped` or `neutral` fails closed
            for bad_req_conclusion in ("skipped", "neutral"):
                mutated = [
                    dict(c, conclusion=bad_req_conclusion) if c["name"] == "Security Audit" else c
                    for c in full_ci_checks
                ]
                self.assertEqual(run_gate([same_release_job] + mutated, []).returncode, 1)

            # Earlier failed attempt superseded by a passing re-run (`id: 500 > id: 105`) passes; reverse fails closed
            flake_old_fail = {
                "id": 50,
                "name": "Lint",
                "status": "completed",
                "conclusion": "failure",
                "started_at": "2026-12-18T01:00:00Z",
                "details_url": "https://github.com/architehc/selfware/actions/runs/111110/job/50",
                "app": {"slug": "github-actions"},
            }
            rerun_ok = run_gate(
                [same_release_job, flake_old_fail]
                + [
                    dict(c, started_at="2026-12-18T02:00:00Z") if c["name"] == "Lint" else c
                    for c in full_ci_checks
                ],
                [{"id": 2, "context": "ext/ci", "state": "success"}],
            )
            self.assertEqual(rerun_ok.returncode, 0, rerun_ok.stderr)

            newer_fail = dict(
                flake_old_fail,
                id=999,
                started_at="2026-12-18T03:00:00Z",
            )
            self.assertEqual(
                run_gate([same_release_job] + full_ci_checks + [newer_fail], []).returncode,
                1,
            )

            # Scheduled non-hermetic live-endpoint cron and verified superseded release.yml run IDs
            # do not poison workflow_dispatch release re-runs, while prefix collisions still fail closed.
            scheduled_live_fail = {
                "id": 998,
                "name": "Live endpoint (deepseek-v4.1-flash)",
                "status": "completed",
                "conclusion": "failure",
                "details_url": "https://github.com/architehc/selfware/actions/runs/51942418459/job/1",
                "app": {"slug": "github-actions"},
            }
            old_release_self_fail = {
                "id": 997,
                "name": "Pre-sign CI & locked test gate",
                "status": "completed",
                "conclusion": "failure",
                "details_url": "https://github.com/architehc/selfware/actions/runs/51935102306/job/7",
                "app": {"slug": "github-actions"},
            }
            self.assertEqual(
                run_gate([same_release_job, old_release_self_fail] + full_ci_checks, []).returncode,
                1,
            )
            self.assertEqual(
                run_gate(
                    [same_release_job, scheduled_live_fail, old_release_self_fail] + full_ci_checks,
                    [],
                    extra_env={"SUPERSEDED_RELEASE_RUN_IDS": "51935102306"},
                ).returncode,
                0,
            )
            spoofed_superseded = dict(
                old_release_self_fail,
                details_url="https://github.com/architehc/selfware/actions/runs/519351023060/job/7",
            )
            self.assertEqual(
                run_gate(
                    [same_release_job, spoofed_superseded] + full_ci_checks,
                    [],
                    extra_env={"SUPERSEDED_RELEASE_RUN_IDS": "51935102306"},
                ).returncode,
                1,
            )

        # 2. Dynamically verify deploy/contained/Dockerfile mandatory SELFWARE_BIN_SHA256 & run-contained.sh build wiring
        df_text = (REPO_ROOT / "deploy/contained/Dockerfile").read_text()
        run_m = re.search(
            r"RUN set -eu; \\\n(.*?)chmod 0755 /usr/local/bin/selfware",
            df_text,
            re.S,
        )
        self.assertIsNotNone(run_m, "missing SHA-256 RUN guard in deploy/contained/Dockerfile")
        raw_df_verify = run_m.group(1).replace("\\\n", "\n")

        with tempfile.TemporaryDirectory(prefix="m6_contained_sha_") as td:
            root = Path(td)
            staged_bin = root / "staged-selfware"
            staged_bin.write_bytes(b"\x7fELF-selfware-contained-test-binary\n")
            expected_digest = hashlib.sha256(staged_bin.read_bytes()).hexdigest()

            bin_dir = root / "bin"
            bin_dir.mkdir()
            # Hermetic sha256sum shim so macOS hosts without GNU sha256sum execute the exact Dockerfile verification snippet
            _write_exec(
                bin_dir / "sha256sum",
                f"#!{sys.executable}\n"
                "import hashlib, pathlib, sys\n"
                "if sys.argv[1:] == ['-c', '-']:\n"
                "    line = sys.stdin.read().strip()\n"
                "    want, path = line.split(None, 1)\n"
                "    got = hashlib.sha256(pathlib.Path(path.strip()).read_bytes()).hexdigest()\n"
                "    sys.exit(0 if got == want.lower() else 1)\n"
                "for p in sys.argv[1:]:\n"
                "    print(hashlib.sha256(pathlib.Path(p).read_bytes()).hexdigest() + '  ' + p)\n",
            )
            df_verify_script = "set -eu\n" + raw_df_verify.replace("/usr/local/bin/selfware", str(staged_bin))

            def run_df_guard(sha_val: str) -> subprocess.CompletedProcess:
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["SELFWARE_BIN_SHA256"] = sha_val
                return subprocess.run(["sh", "-c", df_verify_script], env=env, capture_output=True, text=True, check=False)

            # Empty, malformed, and wrong SHA-256 all fail closed; exact 64-hex SHA-256 passes
            res_empty = run_df_guard("")
            self.assertNotEqual(res_empty.returncode, 0)
            self.assertIn("SELFWARE_BIN_SHA256 build-arg is required", res_empty.stderr)
            self.assertNotEqual(run_df_guard("not-a-64-hex-sha").returncode, 0)
            self.assertNotEqual(run_df_guard("0" * 64).returncode, 0)
            self.assertEqual(run_df_guard(expected_digest.upper()).returncode, 0)

            # Test `run-contained.sh build` computes and passes `--build-arg SELFWARE_BIN_SHA256=<digest>`
            (root / "deploy/contained").mkdir(parents=True)
            (root / "scripts").mkdir(parents=True)
            shutil.copy2(REPO_ROOT / "deploy/contained/run-contained.sh", root / "deploy/contained/run-contained.sh")
            shutil.copy2(REPO_ROOT / "deploy/contained/Dockerfile", root / "deploy/contained/Dockerfile")
            shutil.copy2(REPO_ROOT / "scripts/container_runtime.sh", root / "scripts/container_runtime.sh")
            docker_args_log = root / "docker_build_args.json"
            _write_exec(
                bin_dir / "docker",
                f"#!{sys.executable}\n"
                "import json, os, pathlib, sys\n"
                "if sys.argv[1:2] == ['info']:\n"
                "    sys.exit(0)\n"
                "pathlib.Path(os.environ['DOCKER_ARGS_LOG']).write_text(json.dumps(sys.argv[1:]))\n"
                "sys.exit(0)\n",
            )
            build_env = os.environ.copy()
            build_env["PATH"] = f"{bin_dir}:{build_env.get('PATH', '')}"
            build_env["SELFWARE_CONTAINER_RUNTIME"] = "docker"
            build_env["SELFWARE_BINARY"] = str(staged_bin)
            build_env["DOCKER_ARGS_LOG"] = str(docker_args_log)
            build_env.pop("SELFWARE_BIN_SHA256", None)

            res_build = subprocess.run(
                ["bash", str(root / "deploy/contained/run-contained.sh"), "build"],
                env=build_env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res_build.returncode, 0, res_build.stderr)
            recorded_argv = json.loads(docker_args_log.read_text())
            self.assertIn("--build-arg", recorded_argv)
            self.assertIn(f"SELFWARE_BIN_SHA256={expected_digest}", recorded_argv)

            # Mismatched caller-supplied SELFWARE_BIN_SHA256 fails closed before invoking docker build
            docker_args_log.unlink()
            bad_build_env = dict(build_env, SELFWARE_BIN_SHA256="f" * 64)
            res_bad_build = subprocess.run(
                ["bash", str(root / "deploy/contained/run-contained.sh"), "build"],
                env=bad_build_env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_bad_build.returncode, 0)
            self.assertFalse(docker_args_log.exists(), "docker build must not run on SHA-256 mismatch")

        # 3. Docs parity: two-layer --offline/--sandbox, multi-account keychain purge, /releases/latest/download/install.sh, Lean & docs counts
        readme_text = (REPO_ROOT / "README.md").read_text()
        changelog_text = (REPO_ROOT / "CHANGELOG.md").read_text()
        privacy_text = (REPO_ROOT / "PRIVACY.md").read_text()
        limitations_text = (REPO_ROOT / "docs/limitations.md").read_text()
        getting_started_text = (REPO_ROOT / "docs/getting-started.md").read_text()
        k8s_readme_text = (REPO_ROOT / "k8s/README.md").read_text()

        self.assertNotIn("enforces strict zero internet egress — blocking all non-loopback", readme_text)
        self.assertNotIn("Process-Wide `--offline` Zero-Egress Enforcement Across All Agent Tools", changelog_text)
        self.assertIn("--sandbox", readme_text)
        self.assertIn("connect()", readme_text)
        self.assertIn("--sandbox", changelog_text)
        self.assertIn("--sandbox", limitations_text)
        self.assertIn("connect()", limitations_text)

        self.assertNotIn("`58,444` lines, `1,973` `theorem`", changelog_text)
        self.assertIn("`61,923` lines, `2,082` public `theorem`", changelog_text)

        self.assertIn("while security delete-generic-password -s selfware-api-key >/dev/null 2>&1; do :; done", privacy_text)
        self.assertIn("secret-tool clear service selfware-api-key", privacy_text)
        self.assertIn("cmdkey /list", privacy_text)

        for doc_label, doc_body in (
            ("README.md", readme_text),
            ("docs/getting-started.md", getting_started_text),
            ("k8s/README.md", k8s_readme_text),
        ):
            self.assertIn("/releases/latest/download/install.sh", doc_body, doc_label)
            self.assertIn("--version v0.9.35", doc_body, doc_label)
        self.assertNotIn('git rev-parse --short=12 v0.9.35)', k8s_readme_text)

        tracked_docs = [
            p
            for p in subprocess.check_output(
                ["git", "-C", str(REPO_ROOT), "ls-files", "docs"],
                text=True,
            ).splitlines()
            if p.endswith(".md")
        ]
        tracked_docs_no_reviews = [p for p in tracked_docs if not p.startswith("docs/reviews/")]
        self.assertIn(
            f"{len(tracked_docs)} git-tracked Markdown docs; {len(tracked_docs_no_reviews)} excluding docs/reviews/",
            readme_text,
        )

    def test_live_endpoint_scoping_curl_stdin_redaction_release_disk_parity_pil_and_guidelines_ws(self):
        import sys

        live_ep_text = (REPO_ROOT / ".github/workflows/live-endpoint.yml").read_text(encoding="utf-8")
        live_sh_text = (REPO_ROOT / "scripts/live_endpoint_check.sh").read_text(encoding="utf-8")
        rel_text = (REPO_ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        parity_text = (REPO_ROOT / "scripts/check_ci_parity.sh").read_text(encoding="utf-8")
        guidelines_text = (REPO_ROOT / "docs/SELFWARE_DESIGN_WEBSITE_GUIDELINES.md").read_text(encoding="utf-8")

        # 1. P1 #16: live-endpoint.yml scopes SELFWARE_LIVE_API_KEY strictly to https://llm.selfware.design(/...),
        #    purges stale microsoft/azure apt lists before BOTH apt-get update calls, uses curl -K - stdin config,
        #    traps EXIT INT TERM, and redacts response body snippets.
        self.assertNotIn("${{ secrets.SELFWARE_LIVE_API_KEY || 'EMPTY' }}", live_ep_text)
        secret_lines = [ln for ln in live_ep_text.splitlines() if "secrets.SELFWARE_LIVE_API_KEY" in ln]
        self.assertEqual(len(secret_lines), 2)
        for ln in secret_lines:
            self.assertIn("startsWith(", ln)
            self.assertIn("'https://llm.selfware.design/'", ln)
            self.assertIn("== 'https://llm.selfware.design'", ln)
            self.assertIn("|| 'EMPTY'", ln)
        self.assertEqual(live_ep_text.count('echo "SELFWARE_API_KEY=EMPTY" >> "$GITHUB_ENV"'), 2)

        apt_updates = [i for i, ln in enumerate(live_ep_text.splitlines()) if "apt-get update" in ln]
        self.assertEqual(len(apt_updates), 2)
        ep_lines = live_ep_text.splitlines()
        for idx in apt_updates:
            window = "\n".join(ep_lines[max(0, idx - 3) : idx + 1])
            self.assertIn("sudo rm -f /etc/apt/sources.list.d/microsoft*.list /etc/apt/sources.list.d/azure*.list || true", window)

        self.assertNotIn('-H "Authorization: Bearer', live_ep_text)
        self.assertEqual(live_ep_text.count("curl -K -"), 2)
        self.assertEqual(live_ep_text.count("EXIT INT TERM"), 2)
        self.assertGreaterEqual(live_ep_text.count("redact_body_snippet"), 4)

        # 2. P1 #16: scripts/live_endpoint_check.sh uses trap cleanup EXIT INT TERM before mktemp,
        #    passes Authorization via curl -K - stdin (zero argv leak), and redacts logged body snippets.
        self.assertNotIn('-H "Authorization: Bearer', live_sh_text)
        self.assertIn("curl -K -", live_sh_text)
        self.assertIn("trap cleanup EXIT INT TERM", live_sh_text)
        self.assertLess(live_sh_text.index("trap cleanup EXIT INT TERM"), live_sh_text.index("mktemp"))
        self.assertIn("redact_body_snippet", live_sh_text)

        # Dynamically execute scripts/live_endpoint_check.sh with a stub curl to verify:
        #   (a) Authorization token is passed on stdin (-K -) and NEVER in argv,
        #   (b) 502 error body secrets (Bearer, sk-, api_key, token, authorization, raw key) & control chars are redacted,
        #   (c) mktemp preflight files are cleaned up on failure exit.
        with tempfile.TemporaryDirectory(prefix="slice10_live_ep_") as td:
            root = Path(td)
            bin_dir = root / "bin"
            tmp_sub = root / "tmpdir"
            out_dir = root / "out"
            bin_dir.mkdir()
            tmp_sub.mkdir()
            fake_selfware = root / "selfware"
            _write_exec(fake_selfware, "#!/usr/bin/env bash\nexit 0\n")
            fake_cfg = root / "live.toml"
            fake_cfg.write_text('endpoint = "https://llm.selfware.design/v1"\nmodel = "test"\n', encoding="utf-8")
            argv_log = root / "curl_argv.json"
            stdin_log = root / "curl_stdin.txt"

            _write_exec(
                bin_dir / "curl",
                f"#!{sys.executable}\n"
                "import json, os, pathlib, sys\n"
                "args = sys.argv[1:]\n"
                "pathlib.Path(os.environ['CURL_ARGV_LOG']).write_text(json.dumps(args), encoding='utf-8')\n"
                "stdin_data = sys.stdin.read() if '-K' in args else ''\n"
                "pathlib.Path(os.environ['CURL_STDIN_LOG']).write_text(stdin_data, encoding='utf-8')\n"
                "hdr_path = args[args.index('-D') + 1]\n"
                "body_path = args[args.index('-o') + 1]\n"
                "pathlib.Path(hdr_path).write_text('HTTP/1.1 502 Bad Gateway\\r\\nServer: test-gw\\r\\n\\r\\n', encoding='utf-8')\n"
                "leaked_body = (\n"
                "    '\\x1b[31m\\x07{\"error\":\"upstream auth failed\",'\n"
                "    '\"echo_bearer\":\"Bearer liveBearerSecret999\",'\n"
                "    '\"openai\":\"sk-proj-LeakedSecretKey123456\",'\n"
                "    '\"api_key\":\"rawApiKeyVal777\",'\n"
                "    '\"token\":\"rawTokenVal888\",'\n"
                "    '\"authorization\":\"Basic YWRtaW46cGFzcw==\",'\n"
                "    '\"caller\":\"myCustomLiveKey_XYZ987\"}' \n"
                ")\n"
                "pathlib.Path(body_path).write_text(leaked_body, encoding='utf-8')\n"
                "sys.stdout.write('502')\n"
                "sys.exit(0)\n",
            )

            env = os.environ.copy()
            env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
            env["TMPDIR"] = str(tmp_sub)
            env["OUT_DIR"] = str(out_dir)
            env["SELFWARE_CONFIG"] = str(fake_cfg)
            env["SELFWARE_ENDPOINT"] = "https://llm.selfware.design/v1"
            env["SELFWARE_API_KEY"] = "myCustomLiveKey_XYZ987"
            env["CURL_ARGV_LOG"] = str(argv_log)
            env["CURL_STDIN_LOG"] = str(stdin_log)

            res = subprocess.run(
                ["bash", str(REPO_ROOT / "scripts/live_endpoint_check.sh"), str(fake_selfware)],
                env=env,
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res.returncode, 0)
            recorded_argv = json.loads(argv_log.read_text(encoding="utf-8"))
            self.assertNotIn("myCustomLiveKey_XYZ987", " ".join(recorded_argv))
            self.assertNotIn("Authorization", " ".join(recorded_argv))
            self.assertIn("-K", recorded_argv)
            self.assertIn('header = "Authorization: Bearer myCustomLiveKey_XYZ987"', stdin_log.read_text(encoding="utf-8"))

            for forbidden_secret in (
                "myCustomLiveKey_XYZ987",
                "liveBearerSecret999",
                "sk-proj-LeakedSecretKey123456",
                "rawApiKeyVal777",
                "rawTokenVal888",
                "YWRtaW46cGFzcw==",
                "\x1b",
                "\x07",
            ):
                self.assertNotIn(forbidden_secret, res.stderr)
                self.assertNotIn(forbidden_secret, res.stdout)
            self.assertIn("[REDACTED]", res.stderr)
            self.assertEqual(list(tmp_sub.iterdir()), [], "preflight mktemp files must be cleaned up by trap")

        # 3. P1 #16: release.yml sweeps Free runner disk space (`if: runner.os == 'Linux'`) to the build matrix job too
        build_section = rel_text.split("\n  build:\n", 1)[1].split("\n  sbom:\n", 1)[0]
        self.assertIn("- name: Free runner disk space", build_section)
        self.assertIn("if: runner.os == 'Linux'", build_section)
        self.assertIn(
            "sudo rm -rf /usr/local/lib/android /opt/ghc /usr/local/share/boost /opt/hostedtoolcache/CodeQL",
            build_section,
        )
        self.assertLess(
            build_section.index("- name: Free runner disk space"),
            build_section.index("- name: Build release binary"),
        )

        # 4. P2: check_ci_parity.sh never mutates host Python (--user / --break-system-packages),
        #    uses isolated ${SCRATCH_DIR}/pil-venv, and runs all non-Pillow selfware-mobile tests in incomplete-parity mode.
        self.assertNotIn("--user", parity_text)
        self.assertNotIn("--break-system-packages", parity_text)
        self.assertIn('PIL_VENV_DIR="${SCRATCH_DIR}/pil-venv"', parity_text)
        self.assertIn('install_pil_shim "${PIL_VENV_DIR}/bin/python"', parity_text)
        self.assertIn('cargo test -p selfware-mobile --lib "${MOBILE_NON_PIL_TEST_ARGS[@]}"', parity_text)
        self.assertIn('cargo test -p selfware-mobile --test e2e_substrate_suite </dev/null -- "${MOBILE_PIL_STORE_ASSET_SKIPS[@]}"', parity_text)
        for pil_skip in (
            "--skip t2_f11_01_02_store_composer_rejects_rgba_alpha_and_wrong_dimensions",
            "--skip t2_f11_03_store_composer_missing_inputs_exits_with_code_2",
            "--skip t2_f11_05_store_composer_feature_only_and_demo_all_produce_opaque_rgb_pngs",
            "--skip t1_f11_01_to_05_and_t4_07_live_store_submission_assets_complete_and_opaque_rgb",
            "--skip t2_f11_04_store_verifier_rejects_zero_byte_corrupted_truncated_and_trns_pngs",
            "--skip t5_verify_rendered_png_rejects_bad_crc_trns_missing_iend_trailing_16bit_and_sips_respects_light_theme",
            "--skip t3_14_and_t4_07_live_store_assets_less_phi_palette_light_dark_and_zero_chrome",
        ):
            self.assertIn(pil_skip, parity_text)

        # 5. P2: docs/SELFWARE_DESIGN_WEBSITE_GUIDELINES.md has zero trailing whitespace on line 5 or anywhere else
        for line_no, ln in enumerate(guidelines_text.splitlines(), 1):
            self.assertEqual(
                ln,
                ln.rstrip(" \t"),
                f"Trailing whitespace on docs/SELFWARE_DESIGN_WEBSITE_GUIDELINES.md:{line_no}",
            )

        # 6. Every non-PowerShell `run: |` script in `.github/workflows/release.yml` passes `bash -n`
        #    (guards against indented heredoc terminators inside `if ... fi` blocks).
        rel_lines = rel_text.splitlines()
        idx = 0
        checked_blocks = 0
        while idx < len(rel_lines):
            stripped = rel_lines[idx].lstrip()
            if stripped.startswith("run: |"):
                indent = len(rel_lines[idx]) - len(stripped)
                header_ctx = "\n".join(rel_lines[max(0, idx - 4) : idx + 1]).lower()
                start_line = idx + 1
                idx += 1
                block = []
                base_indent = None
                while idx < len(rel_lines):
                    raw_ln = rel_lines[idx]
                    if raw_ln.strip() == "":
                        block.append("")
                        idx += 1
                        continue
                    cur_indent = len(raw_ln) - len(raw_ln.lstrip())
                    if cur_indent <= indent:
                        break
                    if base_indent is None:
                        base_indent = cur_indent
                    block.append(raw_ln[base_indent:] if len(raw_ln) >= base_indent else "")
                    idx += 1
                if "shell: pwsh" in header_ctx or "shell: powershell" in header_ctx:
                    continue
                import textwrap
                script = textwrap.dedent("\n".join(block)).replace("${{", "X").replace("}}", "X")
                syntax_res = subprocess.run(
                    ["bash", "-n"],
                    input=script.encode("utf-8"),
                    capture_output=True,
                )
                self.assertEqual(
                    syntax_res.returncode,
                    0,
                    f"bash -n failed for release.yml run block at line {start_line}: {syntax_res.stderr.decode('utf-8', errors='replace')}",
                )
                checked_blocks += 1
            else:
                idx += 1
        self.assertGreaterEqual(checked_blocks, 6)


if __name__ == "__main__":
    unittest.main()
