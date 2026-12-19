"""Synthetic output only. No capture or desktop access."""
from pathlib import Path
import struct
import sys
import zlib

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from sandbox_sdk.artifacts import create_frame


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def test_one_pixel_fixture_is_created_once(tmp_path):
    header = struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
    data += chunk(b"IDAT", zlib.compress(b"\0\xff\xff\xff")) + chunk(b"IEND", b"")
    with create_frame(tmp_path, "frame-01.png") as output:
        output.write(data)
    with pytest.raises(ValueError):
        create_frame(tmp_path, "frame-01.png")
    assert (tmp_path / "frame-01.png").read_bytes() == data


@pytest.mark.parametrize("name", [
    "", "frame-.png", "../frame-a.png", r"..\frame-1.png", "CON.png", "frame-1.png:stream",
    "/frame-1.png", r"\\server\share\frame-1.png", "frame-1.png ", "frame-1.png.",
    "frame-1.png\n", "frame-1.jpg", "frame-" + "x" * 65 + ".png",
])
def test_invalid_artifact_name(tmp_path, name):
    with pytest.raises(ValueError):
        create_frame(tmp_path, name)
    assert not list(tmp_path.iterdir())


def test_trusted_directory_required(tmp_path):
    for root in [Path("."), tmp_path / "missing", tmp_path / ".."]:
        with pytest.raises(ValueError):
            create_frame(root, "frame-x.png")


def test_refuse_reparse_ancestor(tmp_path, monkeypatch):
    from types import SimpleNamespace
    import stat

    original = Path.lstat

    def reparse(folder):
        if folder == tmp_path.parent:
            return SimpleNamespace(st_mode=stat.S_IFDIR, st_file_attributes=stat.FILE_ATTRIBUTE_REPARSE_POINT)
        return original(folder)

    monkeypatch.setattr(Path, "lstat", reparse)
    with pytest.raises(ValueError, match="Unsafe"):
        create_frame(tmp_path, "frame-x.png")
