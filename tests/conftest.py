from __future__ import annotations

import sys
import os
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
root_text = str(ROOT)
if root_text not in sys.path:
    sys.path.insert(0, root_text)

os.environ.setdefault("BTB_SKIP_INITIAL_TIME_SYNC", "1")

# pytest's argv[0] does not end with .py, which makes util.get_exec_path() fall
# back to the interpreter directory. Point it at the repo so temp/log dirs stay
# inside the checkout, and give ConfigDB a throwaway config/cookies file.
if not str(sys.argv[0]).endswith(".py"):
    sys.argv[0] = str(ROOT / "main.py")
import tempfile

_tmpdir = tempfile.mkdtemp(prefix="btb-tests-")
os.environ.setdefault("BTB_CONFIG_PATH", str(Path(_tmpdir) / "config.json"))
os.environ.setdefault("BTB_COOKIES_PATH", str(Path(_tmpdir) / "cookies.json"))

# Termux's Python 3.14 ships a broken `array` extension (dlopen fails on
# _PyType_AllocNoTrack), so `loguru` cannot import because it pulls in
# multiprocessing. In that environment only, install a no-op logger stub.
try:  # pragma: no cover - host-python dependent
    import loguru  # noqa: F401
except Exception:
    import types

    _module = types.ModuleType("loguru")

    class _Logger:
        def __getattr__(self, _name):
            def _noop(*_args, **_kwargs):
                return None

            return _noop

    _module.logger = _Logger()
    sys.modules["loguru"] = _module
