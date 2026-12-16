#!/usr/bin/env python3
"""
Unit tests for Selfware Mascot Assistant: "Phi the Fox" (Φ)
Verifies:
- Asset presence (HTML, JS modules, CSS, image assets)
- English Grapheme-to-Phoneme (G2P) & Viseme coverage
- 10-viseme standard set completeness
- Reading mission structure and line targeting
- HTTP server responsiveness and MIME type handling
"""

import importlib.util
import os
import sys
import tempfile
import unittest
import threading
import time
import urllib.request
import http.server
import socketserver
from pathlib import Path

ROOT_DIR = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PHI_DIR = os.path.join(ROOT_DIR, "src", "evolve", "web", "phi")

EXPECTED_VISEMES = {
    'rest', 'mbp', 'etc', 'ai', 'e', 'o', 'u', 'fv', 'l_th', 'wq'
}

class PhiAssistantTests(unittest.TestCase):
    def test_all_phi_modules_and_assets_exist(self):
        required_files = [
            "index.html",
            "style.css",
            "app.js",
            "phi_rig.js",
            "phi_viseme.js",
            "phi_focus.js",
            "phi_agent.js",
            os.path.join("assets", "fox_phi_portrait.jpg"),
            os.path.join("assets", "fox_phi_banner.jpg"),
            os.path.join("assets", "selfware-seal.png"),
            os.path.join("assets", "favicon-64.png"),
        ]
        for rel_path in required_files:
            abs_path = os.path.join(PHI_DIR, rel_path)
            self.assertTrue(os.path.isfile(abs_path), f"Missing expected Phi component: {rel_path}")

    def test_rig_declares_all_ten_visemes(self):
        rig_path = os.path.join(PHI_DIR, "phi_rig.js")
        with open(rig_path, "r", encoding="utf-8") as f:
            content = f.read()

        for viseme in EXPECTED_VISEMES:
            self.assertIn(f"'{viseme}'", content, f"Viseme {viseme} missing in phi_rig.js")

    def test_viseme_engine_contains_english_lexicon_and_heuristics(self):
        viseme_path = os.path.join(PHI_DIR, "phi_viseme.js")
        with open(viseme_path, "r", encoding="utf-8") as f:
            content = f.read()

        self.assertIn("COMMON_LEXICON", content)
        self.assertIn("PHONEME_TO_VISEME", content)
        self.assertIn("wordToVisemes", content)
        self.assertIn("sentenceToVisemes", content)

        # Check key security / selfware words in lexicon
        for word in ["selfware", "phi", "security", "container", "sandbox", "docker", "code", "fox"]:
            self.assertIn(f"'{word}'", content, f"Word {word} missing in COMMON_LEXICON")

    def test_agent_orchestrator_has_core_missions(self):
        agent_path = os.path.join(PHI_DIR, "phi_agent.js")
        with open(agent_path, "r", encoding="utf-8") as f:
            content = f.read()

        self.assertIn("container_security", content)
        self.assertIn("volume_sanitizer", content)
        self.assertIn("radix_attention", content)
        self.assertIn("generateReadingScriptForCode", content)
        self.assertIn("runMission", content)

    def test_local_server_serves_phi_workspace(self):
        web_root = os.path.join(ROOT_DIR, "src", "evolve", "web")
        test_port = 8799

        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=web_root, **kwargs)

        socketserver.TCPServer.allow_reuse_address = True
        httpd = socketserver.TCPServer(("", test_port), Handler)
        server_thread = threading.Thread(target=httpd.serve_forever, daemon=True)
        server_thread.start()
        time.sleep(0.3)

        try:
            url = f"http://localhost:{test_port}/phi/index.html"
            with urllib.request.urlopen(url, timeout=3) as resp:
                self.assertEqual(resp.status, 200)
                body = resp.read().decode("utf-8")
                self.assertIn("Phi Mascot Assistant", body)
                self.assertIn("app.js", body)
                self.assertIn("style.css", body)

            # Check JS module loading
            js_url = f"http://localhost:{test_port}/phi/phi_rig.js"
            with urllib.request.urlopen(js_url, timeout=3) as resp:
                self.assertEqual(resp.status, 200)
                self.assertIn("javascript", resp.headers.get("Content-Type", "").lower())
        finally:
            httpd.shutdown()

    def test_tmux_game_arena_profile_distinguishes_not_found_from_poisoned_loads(self):
        game_path = os.path.join(ROOT_DIR, "scripts", "phi_tmux_game.py")
        spec = importlib.util.spec_from_file_location("phi_tmux_game", game_path)
        game = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = game
        spec.loader.exec_module(game)

        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp).resolve()

            # 1. Genuine missing file (`not lexists`) returns clean default (`load_error is None`) and saves cleanly.
            clean = game.load_arena_profile(ws)
            self.assertIsNone(clean.get("load_error"))
            clean["xp"] = 120
            self.assertTrue(game.save_arena_profile(ws, clean))
            reloaded = game.load_arena_profile(ws)
            self.assertIsNone(reloaded.get("load_error"))
            self.assertEqual(reloaded["xp"], 120)

            # 2. Corrupt JSON poisons load and blocks `save_arena_profile` from overwriting the corrupt file.
            prof_path = ws / ".selfware" / "phi" / "arena_profile.json"
            prof_path.write_text("{corrupt-json", encoding="utf-8")
            poisoned = game.load_arena_profile(ws)
            self.assertIsNotNone(poisoned.get("load_error"))
            self.assertIn("corrupt", poisoned["load_error"])
            self.assertFalse(game.save_arena_profile(ws, poisoned))
            self.assertFalse(game.save_arena_profile(ws, game.default_arena_profile()))
            self.assertEqual(prof_path.read_text(encoding="utf-8"), "{corrupt-json")

            # Removing the corrupt file clears the latch and allows saving again.
            prof_path.unlink()
            recovered = game.load_arena_profile(ws)
            self.assertIsNone(recovered.get("load_error"))
            self.assertTrue(game.save_arena_profile(ws, recovered))

            # 3. Broken/dangling symlink MUST NOT look like FileNotFoundError (`load_error` must be set).
            prof_path.unlink()
            os.symlink(ws / "nonexistent_target.json", prof_path)
            dangling = game.load_arena_profile(ws)
            self.assertEqual(dangling.get("load_error"), "symlink_arena_profile")
            self.assertFalse(game.save_arena_profile(ws, dangling))
            self.assertTrue(os.path.islink(prof_path))

            # 4. Dangling symlink on `.selfware` itself is also distinguished from FileNotFoundError.
            ws2 = ws / "sub_ws"
            ws2.mkdir()
            os.symlink(ws / "missing_selfware_dir", ws2 / ".selfware")
            dangling_dir = game.load_arena_profile(ws2)
            self.assertEqual(dangling_dir.get("load_error"), "symlink_.selfware")
            self.assertFalse(game.save_arena_profile(ws2, dangling_dir))

if __name__ == "__main__":
    unittest.main()
