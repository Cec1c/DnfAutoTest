"""Create one new frame under a trusted, owner-controlled local run directory."""
from pathlib import Path, PureWindowsPath
import re
import stat
from typing import BinaryIO


def create_frame(run_dir: Path, name: str) -> BinaryIO:
    """The operator sets run_dir. A request can only supply a simple frame filename."""
    if not isinstance(name, str) or not re.fullmatch(r"frame-[a-zA-Z0-9_-]{1,64}\.png", name):
        raise ValueError("Invalid frame name")
    if (not run_dir.is_absolute() or ".." in run_dir.parts
            or PureWindowsPath(run_dir).drive.startswith("\\\\")):
        raise ValueError("Invalid run directory")
    try:
        for folder in (*reversed(run_dir.parents), run_dir):
            info = folder.lstat()
            if (not stat.S_ISDIR(info.st_mode)
                    or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
                raise ValueError("Unsafe run directory")
        return (run_dir / name).open("xb")
    except OSError:
        raise ValueError("Cannot create frame") from None
