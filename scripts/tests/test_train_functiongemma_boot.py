"""Stdlib-only unit tests for fuse_mlx_adapters symlink rejection in train_functiongemma_boot.py."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import sys
import tempfile
from unittest import mock
import unittest


REPO_ROOT = Path(__file__).resolve().parents[2]
TRAIN_SCRIPT = REPO_ROOT / "scripts" / "train_functiongemma_boot.py"


def _load_train_module():
    spec = importlib.util.spec_from_file_location("train_functiongemma_boot_fuse_test", TRAIN_SCRIPT)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load {TRAIN_SCRIPT}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


class FuseMlxAdaptersSymlinkSafetyTests(unittest.TestCase):
    def test_fuse_mlx_adapters_refuses_planted_file_and_ancestor_symlinks(self) -> None:
        tr = _load_train_module()

        class _FakeFusableMod:
            def fuse(self, dequantize: bool = False):
                return "fused_linear"

        class _FakeModel:
            def named_modules(self):
                return [("layers.0.self_attn.q_proj", _FakeFusableMod())]

            def update_modules(self, tree) -> None:
                pass

        def _fake_load(base_model: str, adapter_path: str | None = None, return_config: bool = True):
            return _FakeModel(), object(), {"model_type": "gemma3"}

        def _naive_save(dst: Path, base_model: str, model, tokenizer, config, donate_model: bool = False):
            # Simulates mlx_lm.utils.save writing directly via open(..., "w") without O_NOFOLLOW
            dst_path = Path(dst)
            (dst_path / "config.json").write_text('{"overwritten": true}\n', encoding="utf-8")
            (dst_path / "model.safetensors").write_bytes(b"OVERWRITTEN_WEIGHTS")
            (dst_path / "tokenizer.json").write_text('{"tok": true}\n', encoding="utf-8")

        fake_mlx = {
            "load": _fake_load,
            "save": _naive_save,
            "tree_unflatten": lambda items: dict(items),
        }

        with tempfile.TemporaryDirectory() as tmp_work, tempfile.TemporaryDirectory() as tmp_victim:
            work = Path(tmp_work)
            victim_dir = Path(tmp_victim)
            victim_cfg = victim_dir / "victim_config.json"
            victim_weights = victim_dir / "victim_model.safetensors"
            victim_cfg.write_text("KEEP_VICTIM_CONFIG\n", encoding="utf-8")
            victim_weights.write_bytes(b"KEEP_VICTIM_WEIGHTS")

            adapter_dir = work / "adapter"
            adapter_dir.mkdir()

            with mock.patch.object(tr, "_import_mlx", return_value=fake_mlx):
                # 1. Planted symlink at fused/config.json -> refuses without touching victim_cfg
                fused_cfg_case = work / "out1" / "fused"
                fused_cfg_case.mkdir(parents=True)
                (fused_cfg_case / "config.json").symlink_to(victim_cfg)
                with self.assertRaises((RuntimeError, ValueError)):
                    tr.fuse_mlx_adapters(
                        base_model="base-gemma",
                        adapter_dir=adapter_dir,
                        fused_dir=fused_cfg_case,
                    )
                self.assertEqual(victim_cfg.read_text(encoding="utf-8"), "KEEP_VICTIM_CONFIG\n")

                # 2. Planted symlink at fused/model.safetensors -> refuses without touching victim_weights
                fused_st_case = work / "out2" / "fused"
                fused_st_case.mkdir(parents=True)
                (fused_st_case / "model.safetensors").symlink_to(victim_weights)
                with self.assertRaises((RuntimeError, ValueError)):
                    tr.fuse_mlx_adapters(
                        base_model="base-gemma",
                        adapter_dir=adapter_dir,
                        fused_dir=fused_st_case,
                    )
                self.assertEqual(victim_weights.read_bytes(), b"KEEP_VICTIM_WEIGHTS")

                # 3. Symlinked ancestor directory above fused_dir -> refuses before creating anything in victim_dir
                sym_ancestor = work / "sym_ancestor"
                sym_ancestor.symlink_to(victim_dir)
                with self.assertRaises((RuntimeError, ValueError)):
                    tr.fuse_mlx_adapters(
                        base_model="base-gemma",
                        adapter_dir=adapter_dir,
                        fused_dir=sym_ancestor / "nested" / "fused",
                    )
                self.assertFalse((victim_dir / "nested").exists())

                # 4. Post-save check rejects if save() itself planted a symlink inside fused_dir
                def _bad_post_save(dst: Path, *_args, **_kwargs):
                    (Path(dst) / "tokenizer.json").symlink_to(victim_cfg)

                with mock.patch.dict(fake_mlx, {"save": _bad_post_save}):
                    with self.assertRaises(RuntimeError):
                        tr.fuse_mlx_adapters(
                            base_model="base-gemma",
                            adapter_dir=adapter_dir,
                            fused_dir=work / "out_post" / "fused",
                        )

                # 5. Clean non-symlink fused_dir succeeds and writes real files
                clean_fused = work / "out_clean" / "fused"
                out_path = tr.fuse_mlx_adapters(
                    base_model="base-gemma",
                    adapter_dir=adapter_dir,
                    fused_dir=clean_fused,
                )
                self.assertEqual(out_path, clean_fused)
                self.assertTrue((clean_fused / "config.json").is_file())
                self.assertFalse((clean_fused / "config.json").is_symlink())
                self.assertTrue((clean_fused / "model.safetensors").is_file())
                self.assertFalse((clean_fused / "model.safetensors").is_symlink())


if __name__ == "__main__":
    unittest.main()
