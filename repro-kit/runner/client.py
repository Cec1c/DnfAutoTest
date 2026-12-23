"""One explicit local test launcher, one authenticated session, one artifact directory."""
from __future__ import annotations

import asyncio
import ctypes
import json
import os
import re
import secrets
import socket
import subprocess
import threading
import time
import uuid
from pathlib import Path


def udp_ports(pid):
    """Read actual IPv4 UDP ownership. Never infer a binding from a launch argument."""
    size = ctypes.c_ulong()
    read = ctypes.windll.iphlpapi.GetExtendedUdpTable
    # The endpoint table is shared with other processes and can grow
    # between the size query and the read, especially during a map change.
    buf = None
    for _ in range(4):
        rc = read(buf, ctypes.byref(size), False, socket.AF_INET, 1, 0)
        if rc == 0 and buf is not None:
            break
        if rc != 122:  # ERROR_INSUFFICIENT_BUFFER
            raise OSError(rc, "UDP ownership unavailable")
        size.value += 12 * 32
        buf = ctypes.create_string_buffer(size.value)
    else:
        raise OSError("UDP ownership unstable")
    import struct
    rows = struct.unpack_from("<I", buf)[0]
    ports = set()
    for i in range(rows):
        _, port, owner = struct.unpack_from("<III", buf, 4 + 12*i)
        if owner == pid and port:
            ports.add(socket.ntohs(port & 65535))
    return ports


def process_alive(pid):
    import win32process
    return pid in win32process.EnumProcesses()


def pipe_alive(pipe):
    return pipe.removeprefix("\\\\.\\pipe\\") in os.listdir("\\\\.\\pipe\\")


class Client:
    def __init__(self, name, config, output, provider):
        self.name = name
        self.cfg = config
        self.provider = provider
        self.artifacts = (output / name).resolve()
        self.exe = Path(config["clients"][name]["exe"]).resolve()
        self.proc = self.rpc = self.pid = self.pipe = self.monitor = None
        self.status_handle = None
        self.stop = threading.Event()
        self.violations = 0
        self.samples = 0
        self.ports = set()
        self.runtime = {}
        self.muted = False
        self.scene = None

    def _watch(self):
        import win32gui
        import win32process
        from ctypes.wintypes import RECT
        user = ctypes.windll.user32
        clip = RECT()
        if not user.GetClipCursor(ctypes.byref(clip)):
            self.violations += 1
            return
        while not self.stop.wait(.005):
            self.samples += 1
            now = RECT()
            hwnd = win32gui.GetForegroundWindow()
            if ((hwnd and self.pid and win32process.GetWindowThreadProcessId(hwnd)[1] == self.pid)
                    or not user.GetClipCursor(ctypes.byref(now))
                    or now.right-now.left < clip.right-clip.left or now.bottom-now.top < clip.bottom-clip.top):
                self.violations += 1
                if self.pid and process_alive(self.pid):
                    import win32api
                    handle = win32api.OpenProcess(1, False, self.pid)
                    try:
                        win32api.TerminateProcess(handle, 99)
                    finally:
                        win32api.CloseHandle(handle)
                return

    async def start(self):
        from game_automation_framework.adapters._pipe import Connection, open_pipe
        self.artifacts.mkdir(parents=True, exist_ok=False)
        host = self.cfg["safety"]["game_server_host"]
        args = [self.cfg["launcher"], "--launch-client", "--host", host, "--client-exe", str(self.exe),
                "--profile", self.cfg["profile"], "--artifact-dir", str(self.artifacts), "--timeout-ms", "60000"]
        for value in self.provider.launch_args(self.name):
            args.extend(["--client-arg", value])
        secret = secrets.token_hex(32)
        self.monitor = threading.Thread(target=self._watch, daemon=True)
        self.monitor.start()
        env = {k: v for k, v in os.environ.items() if not k.startswith(("DNF_", "GAME_DRIVER_"))}
        self.proc = await asyncio.create_subprocess_exec(
            *args, cwd=self.exe.parent, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            creationflags=subprocess.CREATE_NO_WINDOW, env=env)
        self.proc.stdin.write(secret.encode("ascii") + b"\n")
        await self.proc.stdin.drain()
        line = await asyncio.wait_for(self.proc.stdout.readline(), 69)
        if not line or secret.encode() in line:
            raise RuntimeError("launcher bootstrap")
        meta = json.loads(line)
        if (meta.get("mode") != "client" or meta.get("token_configured") is not True
                or not re.fullmatch(r"\\\\\.\\pipe\\dnf-autotest-s5a3-[0-9a-f]{32}", meta["pipe"])
                or type(meta.get("pid")) is not int or meta["pid"] <= 0):
            raise RuntimeError("launcher identity")
        self.pid, self.pipe = meta["pid"], meta["pipe"]
        import win32api
        self.status_handle = win32api.OpenProcess(0x1000, False, self.pid)  # QUERY_LIMITED_INFORMATION
        reader, writer = await open_pipe(self.pipe, 65536)
        self.rpc = Connection(reader, writer, lambda *_: None, 65536, auth_token=secret)
        await self.call("session.open", {"client": "dat-repro-"+self.name})

    async def call(self, method, args=None):
        if self.violations or not self.monitor.is_alive() or self.proc.returncode is not None:
            raise RuntimeError("quiet host lost")
        return await self.rpc.call(method, args or {}, asyncio.get_running_loop().time()+10)

    async def snapshot(self, require_audio=True):
        snap = (await self.call("state"))["snapshot"]
        details = snap["details"]
        window = details["client_window"]
        if (window.get("foreground") is not False or window.get("foregroundProcess") is not False
                or window.get("onScreen") is not False or window.get("visibleOnScreenCount") != 0):
            self.violations += 1
            raise RuntimeError("foreground violation")
        audio = details["audio"]
        self.muted = (audio.get("status") == "muted" and audio.get("sessionCount", 0) > 0
                      and audio.get("sessionCount") == audio.get("mutedCount"))
        if audio.get("status") == "failed" or (require_audio and not self.muted):
            raise RuntimeError("mute unverified")
        self.scene = snap.get("scene")
        self.runtime = details["runtime"]
        if require_audio and (self.runtime.get("degradedReasons") != []
                              or self.runtime.get("whiteboxReady") is not True):
            raise RuntimeError("unverified native runtime")
        self.ports = udp_ports(self.pid)
        return snap

    async def act(self, params):
        return await self.call("act", {"actionId": f"{int(time.time()*1000)}:{uuid.uuid4()}", "action": params})

    async def extension(self, name, args):
        return await self.call("extension", {"name": name, "args": args})

    def host_status(self):
        import win32process
        return {"exitCode": (win32process.GetExitCodeProcess(self.status_handle) & 0xffffffff
                            if self.status_handle else None),
                "alive": self.pid is not None and process_alive(self.pid),
                "closed": self.rpc is None or self.rpc.closed,
                "exited": self.proc is None or self.proc.returncode is not None}

    async def close(self):
        try:
            if self.proc:
                self.proc.stdin.close()
                try:
                    if self.rpc:
                        await asyncio.wait_for(self.rpc.close(), 2)
                finally:
                    await asyncio.wait_for(self.proc.wait(), 12 if self.pid else 68)
        finally:
            if self.status_handle:
                self.status_handle.Close()
                self.status_handle = None
            self.stop.set()
            if self.monitor:
                self.monitor.join(1)
        if self.proc and (self.proc.returncode != 0 or self.samples == 0):
            raise RuntimeError("launcher exit")

    def residuals(self):
        pids = sum(int(process_alive(pid)) for pid in (self.pid, self.proc.pid if self.proc else None) if pid)
        return pids, int(bool(self.pipe and pipe_alive(self.pipe))), self.violations
