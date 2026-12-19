#!/usr/bin/env python3
"""Environment & safety doctor for DnfAutoTest (`dat`).

Thin wrapper delegating to `scripts/dat.py doctor` for backwards compatibility.
"""

from __future__ import annotations

import sys
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import dat  # noqa: E402

shutil = dat.shutil


def main(argv: list[str] | None = None) -> int:
    forwarded = list(sys.argv[1:] if argv is None else argv)
    return dat.main(["doctor", *forwarded])


if __name__ == "__main__":
    raise SystemExit(main())
