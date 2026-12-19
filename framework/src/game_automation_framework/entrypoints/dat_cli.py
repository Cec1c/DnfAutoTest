"""Console entrypoint delegating `dat` commands to repository `scripts/dat.py`."""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path


def _find_dat_script() -> Path | None:
    candidates: list[Path] = []
    cwd = Path.cwd().resolve()
    candidates.extend([cwd, *cwd.parents])
    pkg_root = Path(__file__).resolve()
    candidates.extend(pkg_root.parents)
    seen: set[Path] = set()
    for base in candidates:
        if base in seen:
            continue
        seen.add(base)
        script = base / "scripts" / "dat.py"
        if script.is_file():
            return script
    return None


def main(argv: list[str] | None = None) -> int:
    script = _find_dat_script()
    if script is None:
        print(
            "dat: cannot locate scripts/dat.py; run from inside a DnfAutoTest checkout",
            file=sys.stderr,
        )
        return 2
    spec = importlib.util.spec_from_file_location("dnf_autotest_dat_cli", script)
    if spec is None or spec.loader is None:
        print("dat: failed to load scripts/dat.py", file=sys.stderr)
        return 2
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return int(module.main(argv))


if __name__ == "__main__":
    raise SystemExit(main())
