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
        ci_text = (REPO_ROOT / ".github/workflows/ci.yml").read_text()
        k8s_text = (REPO_ROOT / "k8s/deployment.yaml").read_text()

        assert "CHECK_FORMAL_REQUIRE_LEAN=1" in parity_text
        assert "WORKING_TREE" in parity_text
        assert "--exclude-standard" in parity_text
        assert "tests/e2e_suite/run_e2e.py" in parity_text
        assert "tests/e2e_suite/run_r1_r4_e2e.py" in parity_text

        assert "tests/e2e_suite/run_e2e.py" in ci_text
        assert "tests/e2e_suite/run_r1_r4_e2e.py" in ci_text
        assert 'app.kubernetes.io/version: "0.9.22"' in k8s_text
        assert 'image: ghcr.io/architehc/selfware:v0.9.22' in k8s_text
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
        _write_exec(
            bin_dir / "git",
            "#!/bin/bash\n"
            "if [[ \"$*\" == *\"--short\"* ]]; then echo deadbeefcafe; else echo deadbeefcafedeadbeefcafedeadbeefcafe1234; fi\n",
        )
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
                "for arg in \"$@\"; do\n"
                "  if [ \"$arg\" = \":app:assembleDebugAndroidTest\" ]; then\n"
                "    mkdir -p app/build/outputs/apk/androidTest/debug\n"
                f"    cp \"{valid_apk}\" app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk\n"
                "    exit 0\n"
                "  fi\n"
                "done\n"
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
            for tool in ("bash", "sh", "env", "mktemp", "date", "python3", "unzip", "awk", "grep", "sed", "tr", "find", "sort", "tail", "mkdir", "rm", "cp", "mv", "cat", "dirname", "basename", "rmdir", "touch", "chmod"):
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



    def test_mobile_validation_restores_preexisting_xcodeproj_on_xcodegen_failure_and_normal_cleanup(self):
        with tempfile.TemporaryDirectory(prefix="slice10_mob_xcodeproj_restore_") as tmp:
            root = Path(tmp)
            script_path, bin_dir = self._setup_hermetic_mobile_repo(root)

            new_xcfw = root / "prebuilt_xcfw/SelfwareCore.xcframework"
            new_xcfw.mkdir(parents=True, exist_ok=True)
            (new_xcfw / "Info.plist").write_text("<plist>STAGED_XCFW</plist>\n")

            app_dir = root / "mobile/ios/SelfwareSubstrateApp"
            xcodeproj = app_dir / "SelfwareSubstrate.xcodeproj"
            (xcodeproj / "xcuserdata/dev.xcuserdatad").mkdir(parents=True, exist_ok=True)
            (xcodeproj / "project.xcworkspace").mkdir(parents=True, exist_ok=True)

            preexisting_files = {
                "project.pbxproj": b"// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tCUSTOM_DEV_SENTINEL = 0xCAFEBABE;\n}\n",
                "xcuserdata/dev.xcuserdatad/WorkspaceSettings.xcsettings": b"<plist><dict><key>CustomScheme</key><true/></dict></plist>\x00\xff",
                "project.xcworkspace/contents.xcworkspacedata": b"<?xml version='1.0'?><Workspace version='1.0'/>\n",
            }
            for rel_p, raw_b in preexisting_files.items():
                (xcodeproj / rel_p).write_bytes(raw_b)

            def _snapshot_tree(tree_dir: Path) -> dict[str, bytes]:
                snap: dict[str, bytes] = {}
                for fp in sorted(tree_dir.rglob("*")):
                    if fp.is_file():
                        snap[fp.relative_to(tree_dir).as_posix()] = fp.read_bytes()
                return snap

            expected_snapshot = _snapshot_tree(xcodeproj)
            self.assertEqual(expected_snapshot, preexisting_files)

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
                bin_dir / "xcodegen",
                "#!/bin/bash\n"
                "proj=\"\"\n"
                "prev=\"\"\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$prev\" = \"--project\" ]; then proj=\"$a\"; fi\n"
                "  prev=\"$a\"\n"
                "done\n"
                "if [ -e \"$proj/SelfwareSubstrate.xcodeproj\" ]; then\n"
                "  echo 'PREEXISTING_WAS_NOT_MOVED' > \"$STATE_DIR/xcodegen_saw_preexisting.txt\"\n"
                "fi\n"
                "mkdir -p \"$proj/SelfwareSubstrate.xcodeproj\"\n"
                "if [ \"${XCODEGEN_FAIL:-0}\" = \"1\" ]; then\n"
                "  echo 'CORRUPT_PARTIAL_PBXPROJ' > \"$proj/SelfwareSubstrate.xcodeproj/project.pbxproj\"\n"
                "  exit 1\n"
                "fi\n"
                "echo '// GENERATED_BY_XCODEGEN_DURING_RUN' > \"$proj/SelfwareSubstrate.xcodeproj/project.pbxproj\"\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "xcodebuild",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"-version\" ]; then echo 'Xcode 16.2'; exit 0; fi\n"
                "proj_arg=\"\"\n"
                "prev=\"\"\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-project\" ]; then proj_arg=\"$a\"; fi\n"
                "  prev=\"$a\"\n"
                "done\n"
                "if [ -n \"$proj_arg\" ] && [ -f \"$proj_arg/project.pbxproj\" ]; then\n"
                "  cat \"$proj_arg/project.pbxproj\" > \"$STATE_DIR/pbxproj_during_run.txt\"\n"
                "  if [ -d \"$proj_arg/xcuserdata\" ]; then\n"
                "    echo 'LEAKED_XCUSERDATA' > \"$STATE_DIR/leaked_xcuserdata.txt\"\n"
                "  fi\n"
                "fi\n"
                "for a in \"$@\"; do\n"
                "  if [ \"$a\" = \"-list\" ]; then\n"
                "    echo '{\"project\":{\"targets\":[\"SelfwareSubstrate\",\"SelfwareSubstrateTests\"]}}'\n"
                "    exit 0\n"
                "  fi\n"
                "done\n"
                "echo \"Test Suite 'Selected tests' passed at 2026-12-17\"\n"
                "echo \"     Executed 3 tests, with 0 failures (0 unexpected) in 0.12 seconds\"\n"
                "exit 0\n",
            )

            def _env(extra: dict[str, str]) -> dict[str, str]:
                env = os.environ.copy()
                env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
                env["ANDROID_HOME"] = str(root / "no_android")
                env["STATE_DIR"] = str(root)
                env.update(extra)
                return env

            # (a) xcodegen fails after writing partial project.pbxproj -> pre-existing .xcodeproj restored byte-for-byte!
            art_fail = root / "art_xg_fail"
            res_fail = subprocess.run(
                ["bash", str(script_path), "--ios", "--xcframework", str(new_xcfw), "--artifacts-dir", str(art_fail)],
                env=_env({"XCODEGEN_FAIL": "1"}),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(res_fail.returncode, 0)
            rep_fail = json.loads((art_fail / "mobile_validation_report.json").read_text())
            self.assertEqual(next(s for s in rep_fail["stages"] if s["id"] == "ios.s1")["status"], "FAIL")
            self.assertFalse((root / "xcodegen_saw_preexisting.txt").exists())
            self.assertTrue(xcodeproj.is_dir())
            self.assertEqual(_snapshot_tree(xcodeproj), expected_snapshot)
            self.assertEqual(list(app_dir.glob(".SelfwareSubstrate.xcodeproj.prev.*")), [])

            # (b) xcodegen succeeds -> swapped during run and pre-existing .xcodeproj restored byte-for-byte on normal cleanup!
            art_pass = root / "art_xg_pass"
            subprocess.run(
                ["bash", str(script_path), "--ios", "--xcframework", str(new_xcfw), "--artifacts-dir", str(art_pass)],
                env=_env({}),
                capture_output=True,
                text=True,
                check=False,
            )
            rep_pass = json.loads((art_pass / "mobile_validation_report.json").read_text())
            self.assertEqual(next(s for s in rep_pass["stages"] if s["id"] == "ios.s1")["status"], "PASS")
            self.assertEqual(next(s for s in rep_pass["stages"] if s["id"] == "ios.s2")["status"], "PASS")
            self.assertFalse((root / "xcodegen_saw_preexisting.txt").exists())
            self.assertFalse((root / "leaked_xcuserdata.txt").exists())
            self.assertEqual((root / "pbxproj_during_run.txt").read_text(), "// GENERATED_BY_XCODEGEN_DURING_RUN\n")
            self.assertTrue(xcodeproj.is_dir())
            self.assertEqual(_snapshot_tree(xcodeproj), expected_snapshot)
            self.assertEqual(list(app_dir.glob(".SelfwareSubstrate.xcodeproj.prev.*")), [])

            # (c) When no pre-existing .xcodeproj existed, cleanup removes it by default and --keep-xcodeproj preserves it
            shutil.rmtree(xcodeproj)
            art_clean = root / "art_clean_new"
            subprocess.run(
                ["bash", str(script_path), "--ios", "--xcframework", str(new_xcfw), "--artifacts-dir", str(art_clean)],
                env=_env({}),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertFalse(xcodeproj.exists())

            art_keep = root / "art_keep_new"
            subprocess.run(
                [
                    "bash",
                    str(script_path),
                    "--ios",
                    "--xcframework",
                    str(new_xcfw),
                    "--keep-xcodeproj",
                    "--artifacts-dir",
                    str(art_keep),
                ],
                env=_env({}),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertTrue((xcodeproj / "project.pbxproj").is_file())

    def test_mobile_validation_on_device_pm_path_sha256_binding_and_stage_derived_receipts(self):
        import hashlib
        import struct
        import zlib

        with tempfile.TemporaryDirectory(prefix="slice10_mob_pm_bind_") as tmp:
            root = Path(tmp)
            script_path, bin_dir = self._setup_hermetic_mobile_repo(root)

            apk_file = root / "selfware-debug.apk"
            with zipfile.ZipFile(apk_file, "w") as zf:
                zf.writestr("lib/arm64-v8a/libselfware_mobile.so", b"ELF_CORE_ARM64")
                zf.writestr("lib/arm64-v8a/libselfware_mobile_jni.so", b"ELF_JNI_ARM64")
            apk_sha = hashlib.sha256(apk_file.read_bytes()).hexdigest()

            test_apk_file = root / "selfware-debug-androidTest.apk"
            with zipfile.ZipFile(test_apk_file, "w") as zf:
                zf.writestr("classes.dex", b"DEX_ANDROID_TEST")
            test_apk_sha = hashlib.sha256(test_apk_file.read_bytes()).hexdigest()

            sdk_dir = root / "sdk"
            (sdk_dir / "platforms/android-35").mkdir(parents=True, exist_ok=True)

            def _make_png() -> bytes:
                sig = b"\x89PNG\r\n\x1a\n"
                ihdr = struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0)

                def _ck(tag: bytes, data: bytes) -> bytes:
                    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

                raw = b"".join(b"\x00" + (b"\x12\x16\x1c" * 16) for _ in range(16))
                pad = _ck(b"tEXt", b"c\x00" + (b"X" * 1100))
                return sig + _ck(b"IHDR", ihdr) + pad + _ck(b"IDAT", zlib.compress(raw)) + _ck(b"IEND", b"")

            png_path = root / "screen.png"
            png_path.write_bytes(_make_png())

            _write_exec(
                bin_dir / "gradle",
                "#!/bin/bash\n"
                "for arg in \"$@\"; do\n"
                "  if [ \"$arg\" = \":app:assembleDebugAndroidTest\" ]; then\n"
                "    mkdir -p app/build/outputs/apk/androidTest/debug\n"
                f"    cp \"{test_apk_file}\" app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk\n"
                "    exit 0\n"
                "  fi\n"
                "done\n"
                "mkdir -p app/build/test-results/testDebugUnitTest\n"
                "printf '<testsuite name=\"Unit\" tests=\"4\" skipped=\"0\" failures=\"0\" errors=\"0\"/>\\n' > app/build/test-results/testDebugUnitTest/TEST-unit.xml\n"
                "exit 0\n",
            )
            _write_exec(
                bin_dir / "adb",
                "#!/bin/bash\n"
                "if [ \"${1:-}\" = \"version\" ]; then echo 'Android Debug Bridge version 1.0.41'; exit 0; fi\n"
                "if [ \"${1:-}\" = \"start-server\" ]; then exit 0; fi\n"
                "if [ \"${1:-}\" = \"devices\" ]; then\n"
                "  if [ \"${NO_DEVICE:-0}\" = \"1\" ]; then printf 'List of devices attached\\n\\n'; else printf 'List of devices attached\\nemulator-5554\\tdevice\\n'; fi\n"
                "  exit 0\n"
                "fi\n"
                "if [ \"${1:-}\" = \"-s\" ]; then shift 2; fi\n"
                "if [ \"${1:-}\" = \"get-state\" ]; then echo 'device'; exit 0; fi\n"
                "if [ \"${1:-}\" = \"install\" ]; then echo 'Success'; exit 0; fi\n"
                "if [ \"${1:-}\" = \"logcat\" ]; then exit 0; fi\n"
                f"if [ \"${{1:-}}\" = \"exec-out\" ] && [ \"${{2:-}}\" = \"screencap\" ]; then cat \"{png_path}\"; exit 0; fi\n"
                "if [ \"${1:-}\" = \"shell\" ]; then\n"
                "  shift\n"
                "  cmd=\"$*\"\n"
                "  if [[ \"$cmd\" == \"echo __sw_pm_probe__\" ]]; then echo '__sw_pm_probe__'; exit 0; fi\n"
                "  if [[ \"$cmd\" == \"pm path design.selfware.substrate\" ]]; then\n"
                "    printf 'package:/data/app/design.selfware.substrate-1/base.apk\\r\\n'\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == \"pm path design.selfware.substrate.test\" ]]; then\n"
                "    printf 'package:/data/app/design.selfware.substrate.test-1/base.apk\\r\\n'\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"sha256sum '/data/app/design.selfware.substrate-1/base.apk'\"* ]]; then\n"
                "    if [ -f \"$STATE_DIR/instrument_ran\" ] && [ -n \"${POST_SWAP_APK_SHA:-}\" ]; then\n"
                "      echo \"${POST_SWAP_APK_SHA}  /data/app/design.selfware.substrate-1/base.apk\"\n"
                "    else\n"
                "      echo \"${DEVICE_APK_SHA}  /data/app/design.selfware.substrate-1/base.apk\"\n"
                "    fi\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"sha256sum '/data/app/design.selfware.substrate.test-1/base.apk'\"* ]]; then\n"
                "    echo \"${DEVICE_TEST_APK_SHA}  /data/app/design.selfware.substrate.test-1/base.apk\"\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == *\"am instrument\"* ]]; then\n"
                "    touch \"$STATE_DIR/instrument_ran\"\n"
                "    printf 'INSTRUMENTATION_STATUS: class=design.selfware.substrate.LaunchTest\\nINSTRUMENTATION_STATUS: current=1\\nINSTRUMENTATION_STATUS: numtests=1\\nINSTRUMENTATION_STATUS: test=t1\\nINSTRUMENTATION_STATUS_CODE: 1\\nINSTRUMENTATION_STATUS: class=design.selfware.substrate.LaunchTest\\nINSTRUMENTATION_STATUS: current=1\\nINSTRUMENTATION_STATUS: numtests=1\\nINSTRUMENTATION_STATUS: test=t1\\nINSTRUMENTATION_STATUS_CODE: 0\\nINSTRUMENTATION_RESULT: stream=\\nOK (1 test)\\nINSTRUMENTATION_CODE: -1\\n'\n"
                "    exit 0\n"
                "  fi\n"
                "  if [[ \"$cmd\" == \"pidof design.selfware.substrate\" ]]; then echo '9090'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"am start\"* ]]; then echo 'Status: ok'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"ls no_backup\"* ]]; then echo 'vault'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"find no_backup/vault -type f\"* ]]; then echo 'no_backup/vault/apps/a/data.enc'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"head -c 4\"* ]]; then printf 'SWMV'; exit 0; fi\n"
                "  if [[ \"$cmd\" == *\"-name '*.key'\"* ]]; then exit 0; fi\n"
                "fi\n"
                "exit 0\n",
            )
            for tool in ("bash", "sh", "env", "mktemp", "date", "python3", "unzip", "awk", "grep", "sed", "tr", "find", "sort", "tail", "mkdir", "rm", "cp", "mv", "cat", "dirname", "basename", "rmdir", "touch", "chmod", "shasum"):
                real_tool = shutil.which(tool)
                if real_tool and not (bin_dir / tool).exists():
                    (bin_dir / tool).symlink_to(real_tool)

            def _run_pm_case(extra_env: dict[str, str], tag: str) -> tuple[int, dict, dict]:
                (root / "instrument_ran").unlink(missing_ok=True)
                art = root / f"art_{tag}"
                env = {
                    "PATH": str(bin_dir),
                    "HOME": str(root / "empty_home"),
                    "ANDROID_HOME": str(sdk_dir),
                    "ANDROID_SDK_ROOT": str(sdk_dir),
                    "STATE_DIR": str(root),
                    "DEVICE_APK_SHA": apk_sha,
                    "DEVICE_TEST_APK_SHA": test_apk_sha,
                }
                os.makedirs(env["HOME"], exist_ok=True)
                env.update(extra_env)
                proc = subprocess.run(
                    [
                        "bash",
                        str(script_path),
                        "--android",
                        "--apk",
                        str(apk_file),
                        "--test-apk",
                        str(test_apk_file),
                        "--artifacts-dir",
                        str(art),
                    ],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                rep = json.loads((art / "mobile_validation_report.json").read_text())
                rec = json.loads((art / "mobile_artifact_bound_receipt.json").read_text())
                return proc.returncode, rep, rec

            # 1. Matching on-device SHA-256 pre- and post-test -> PASS + verified stage-derived receipt
            rc_ok, rep_ok, rec_ok = _run_pm_case({}, "pm_ok")
            self.assertEqual(rc_ok, 0, rep_ok)
            self.assertEqual(rep_ok["status"], "passed")
            self.assertTrue(rep_ok["verified"])
            self.assertEqual(
                rec_ok["outcomes"],
                {"android.s1": "passed", "android.s2": "passed", "android.s3": "passed"},
            )
            self.assertTrue(rec_ok["verified"])
            s3_details = next(s for s in rep_ok["stages"] if s["id"] == "android.s3")["details"]
            self.assertIn(f"on_device_apk_sha256={apk_sha}", s3_details)
            self.assertIn(f"on_device_androidTest_sha256={test_apk_sha}", s3_details)

            # 2. Mismatched pre-test on-device APK SHA-256 fails closed before instrumentation
            rc_pre_bad, rep_pre_bad, rec_pre_bad = _run_pm_case({"DEVICE_APK_SHA": "a" * 64}, "pm_pre_bad")
            self.assertNotEqual(rc_pre_bad, 0)
            self.assertFalse((root / "instrument_ran").exists())
            self.assertEqual(next(s for s in rep_pre_bad["stages"] if s["id"] == "android.s3")["status"], "FAIL")
            self.assertEqual(rec_pre_bad["status"], "failed")
            self.assertFalse(rec_pre_bad["verified"])

            # 3. Mid-run swap of on-device APK during am instrument fails closed on post-test re-verification
            rc_post_bad, rep_post_bad, rec_post_bad = _run_pm_case({"POST_SWAP_APK_SHA": "b" * 64}, "pm_post_bad")
            self.assertNotEqual(rc_post_bad, 0)
            self.assertTrue((root / "instrument_ran").exists())
            self.assertEqual(next(s for s in rep_post_bad["stages"] if s["id"] == "android.s3")["status"], "FAIL")
            self.assertEqual(rec_post_bad["status"], "failed")
            self.assertFalse(rec_post_bad["verified"])

            # 4. Skipped S2/S3 (no device attached) derives "skipped" stage outcomes (never marks skipped stages "passed")
            rc_skip, rep_skip, rec_skip = _run_pm_case({"NO_DEVICE": "1"}, "pm_skip")
            self.assertNotEqual(rc_skip, 0)
            self.assertEqual(rep_skip["status"], "skipped")
            self.assertFalse(rep_skip["verified"])
            self.assertEqual(
                rec_skip["outcomes"],
                {"android.s1": "passed", "android.s2": "skipped", "android.s3": "skipped"},
            )
            self.assertEqual(rec_skip["status"], "skipped")
            self.assertFalse(rec_skip["verified"])

if __name__ == "__main__":
    unittest.main()
