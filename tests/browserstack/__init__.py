"""BrowserStack 4-pillar & all-OS verification harnesses for Selfware.

Pure Python 3.9+ standard library at module import time so `scripts/check_ci_parity.sh`
and offline unit suites execute hermetically without optional third-party packages.
"""

from __future__ import annotations

__all__ = [
    "appium",
    "pillar1_web",
    "pillar3_quality",
    "pillar4_tm_ai",
]
